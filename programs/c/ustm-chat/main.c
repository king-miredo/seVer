/* USTM-1 chat: a desktop app for the 155,472-parameter tsundere model.
   One terminal control shows the transcript. The input line starts with
   "User: ". /help lists the commands, /cls clears the screen, /retry replaces
   the last turn and tries its message again, /reset clears the conversation, /greedy toggles
   greedy decoding and /quit exits. Esc stops a reply. Closing the window
   exits. */

#include "sver.h"
#include "calcseek_engine.h"
#include <string.h>

#define WIN_W 480
#define WIN_H 320
#define MIN_W 380
#define MIN_H 200
#define TERM_ID 1
#define STATUS_H 22
#define MAX_STEPS 48
#define SEED 0xCAFEBABEu

static uint32_t g_window;
static int g_win_w = WIN_W;
static int g_win_h = WIN_H;
static sver_draw_list draw_list;
static CalcSeekState g_st;
static int32_t g_kda_s[6 * CS_N_Q_HEADS * CS_D_HEAD * CS_D_HEAD];
static uint32_t g_gqa_kv[2 * CS_MAX_SEQ * CS_N_KV_HEADS * CS_D_HEAD];
static int g_greedy;
static int g_pending_input;
static uint32_t g_busy_phase;
static char g_last[SVER_TERMINAL_LINE_MAX + 1];
static int g_have_last;
/* State before the last user turn, so /retry can replace that turn. */
static CalcSeekState g_turn_st;
static int32_t g_turn_kda[6 * CS_N_Q_HEADS * CS_D_HEAD * CS_D_HEAD];
static uint32_t g_turn_kv[2 * CS_MAX_SEQ * CS_N_KV_HEADS * CS_D_HEAD];
static int g_have_turn;

static void write_term(const char *text, uint32_t len) {
    sver_str str;
    str.ptr = text;
    str.len = len;
    (void)sver_terminal_write(g_window, TERM_ID, str);
}

static void write_str(const char *text) {
    write_term(text, (uint32_t)strlen(text));
}

static void write_prompt(void) {
    write_str("User: ");
}

static int append_text(char *buf, int at, const char *text) {
    while (*text != '\0' && at < 63) {
        buf[at++] = *text++;
    }
    return at;
}

static int append_int(char *buf, int at, int value) {
    char digits[12];
    int n = 0;
    if (value < 0) {
        value = 0;
    }
    do {
        digits[n++] = (char)('0' + value % 10);
        value /= 10;
    } while (value > 0);
    while (n > 0 && at < 63) {
        buf[at++] = digits[--n];
    }
    return at;
}

/* Redraw the window surface. The bottom strip is under the terminal control,
   so the app owns it. It shows the remaining context and a ready mark, or a
   moving mark and "Thinking" while a reply runs. The terminal control draws
   on top of the rest of the surface. */
static void show_status(int busy) {
    int status_y = g_win_h - STATUS_H;
    sver_draw_begin(&draw_list, g_window);
    sver_draw_fill(&draw_list, 0, 0, g_win_w, g_win_h, sver_gray(15));
    sver_draw_fill(&draw_list, 0, status_y, g_win_w, STATUS_H, sver_gray(14));

    int left = g_st.max_seq - g_st.pos;
    if (left < 0) {
        left = 0;
    }
    char line[64];
    int n = 0;
    if (busy) {
        g_busy_phase++;
        int32_t mark_x = 8 + (int32_t)(g_busy_phase % 4u) * 8;
        sver_draw_fill(&draw_list, 8, status_y + 7, 40, 8, sver_gray(12));
        sver_draw_fill(&draw_list, mark_x, status_y + 7, 8, 8, sver_gray(3));
        n = append_text(line, n, "Thinking - Esc stops  Context left: ");
        n = append_int(line, n, left);
        sver_str text;
        text.ptr = line;
        text.len = (uint32_t)n;
        sver_draw_text(&draw_list, 56, status_y + 3, sver_gray(2), text, 1);
    } else {
        sver_draw_fill(&draw_list, 8, status_y + 7, 8, 8, sver_gray(3));
        n = append_text(line, n, "Ready  Context left: ");
        n = append_int(line, n, left);
        sver_str text;
        text.ptr = line;
        text.len = (uint32_t)n;
        sver_draw_text(&draw_list, 20, status_y + 3, sver_gray(2), text, 1);
    }
    if (sver_draw_submit(&draw_list) != 0u || sver_is_error(sver_window_present(g_window))) {
        sver_exit(1u);
    }
}

static void resize_window(uint32_t width, uint32_t height, int busy) {
    if (width < MIN_W) {
        width = MIN_W;
    }
    if (height < MIN_H) {
        height = MIN_H;
    }
    g_win_w = (int)width;
    g_win_h = (int)height;
    show_status(busy);
}

static int str_eq(const char *a, const char *b) {
    while (*a != '\0' && *a == *b) {
        a++;
        b++;
    }
    return *a == *b;
}

static void put_greedy_state(void) {
    write_str(g_greedy ? "[greedy on]\n\n" : "[greedy off]\n\n");
}

static void show_help(void) {
    write_str("Commands:\n");
    write_str("  /help    show this list\n");
    write_str("  /cls     clear the screen\n");
    write_str("  /retry   replace the last turn and try again\n");
    write_str("  /reset   clear the conversation\n");
    write_str("  /greedy  toggle greedy decoding\n");
    write_str("  /quit    exit\n\n");
}

static void save_turn_state(void) {
    g_turn_st = g_st;
    g_turn_st.kda_s = (int32_t *)0;
    g_turn_st.gqa_kv = (uint32_t *)0;
    memcpy(g_turn_kda, g_st.kda_s, CS_KDA_S_BYTES);
    memcpy(g_turn_kv, g_st.gqa_kv, CS_KV_BYTES(g_st.max_seq));
    g_have_turn = 1;
}

/* Restore the model state before the turn, but keep the current random
   state so a retry can sample a different reply. */
static void restore_turn_state(void) {
    int32_t *kda_s = g_st.kda_s;
    uint32_t *gqa_kv = g_st.gqa_kv;
    int max_seq = g_st.max_seq;
    uint32_t rng_state = g_st.rng_state;
    g_st = g_turn_st;
    g_st.kda_s = kda_s;
    g_st.gqa_kv = gqa_kv;
    g_st.max_seq = max_seq;
    g_st.rng_state = rng_state;
    memcpy(kda_s, g_turn_kda, CS_KDA_S_BYTES);
    memcpy(gqa_kv, g_turn_kv, CS_KV_BYTES(max_seq));
}

static void reset_chat(const char *why) {
    cs_reset(&g_st, SEED);
    g_have_turn = 0;
    if (why != (const char *)0) {
        write_str("[");
        write_str(why);
        write_str("]\n\n");
    }
}

/* Handle events while a reply runs. Returns 1 when Esc asks to stop the reply.
   Exits on Close. An input line stays pending in the terminal until the reply
   ends; g_pending_input tells the main loop to read it then. */
static int poll_work_events(void) {
    uint32_t record[4];
    int cancel = 0;
    for (;;) {
        uint32_t got = sver_window_get_event(g_window, record);
        if (sver_is_error(got)) {
            sver_exit(1u);
        }
        if (got == 0u) {
            break;
        }
        if (record[0] == SVER_EVENT_CLOSE) {
            sver_exit(0u);
        }
        if (record[0] == SVER_EVENT_RESIZE) {
            resize_window(record[1], record[2], 1);
        }
        if (record[0] == SVER_EVENT_INPUT && record[1] == TERM_ID) {
            g_pending_input = 1;
        }
        if (record[0] == SVER_EVENT_KEY &&
            (sver_key_flags(record[1]) & SVER_KEY_RELEASED) == 0u &&
            sver_key_code(record[1]) == SVER_KEY_ESCAPE) {
            cancel = 1;
        }
    }
    return cancel;
}

static void reply(const char *msg) {
    if (g_st.pos >= g_st.max_seq - 24) {
        reset_chat("conversation cleared");
    }

    int ids[128];
    int n_ids = 0;
    ids[n_ids++] = CS_TOK_USER;
    n_ids += cs_bpe_encode(msg, ids + 1, 118);
    ids[n_ids++] = CS_TOK_ASST;
    write_str("USTM-1: ");
    show_status(1);

    int cancelled = 0;
    for (int i = 0; i < n_ids; i++) {
        if (poll_work_events()) {
            cancelled = 1;
            break;
        }
        cs_step(&g_st, ids[i]);
        show_status(1);
    }

    int reply_ids[MAX_STEPS];
    int n_rep = 0;
    for (int step = 0; !cancelled && step < MAX_STEPS; step++) {
        if (poll_work_events()) {
            cancelled = 1;
            break;
        }
        int nxt = cs_sample(&g_st, reply_ids, n_rep, g_greedy ? 0.0f : 0.65f,
                            g_greedy ? 1.0f : 0.90f, 1.10f);
        if (nxt == CS_TOK_EOS || nxt == CS_TOK_USER || nxt == CS_TOK_PAD) {
            break;
        }
        reply_ids[n_rep++] = nxt;
        char tok[32];
        int tok_len = cs_tok_str(nxt, tok, (int)sizeof(tok));
        if (tok_len > 0) {
            write_term(tok, (uint32_t)tok_len);
        }
        cs_step(&g_st, nxt);
        show_status(1);
    }
    if (cancelled) {
        write_str("\n[stopped]\n\n");
    } else {
        write_str("\n\n");
    }
    show_status(0);
}

static void remember_message(const char *line, uint32_t len) {
    if (len > SVER_TERMINAL_LINE_MAX) {
        len = SVER_TERMINAL_LINE_MAX;
    }
    for (uint32_t i = 0; i < len; i++) {
        g_last[i] = line[i];
    }
    g_last[len] = '\0';
    g_have_last = 1;
}

/* Run one input line. Returns 1 when the main loop should show a new prompt. */
static int handle_line(char *line, uint32_t len) {
    while (len > 0 && (line[len - 1] == '\r' || line[len - 1] == '\n')) {
        len--;
    }
    line[len] = '\0';
    if (len == 0) {
        return 1;
    }
    if (str_eq(line, "/quit") || str_eq(line, "/exit")) {
        sver_exit(0u);
        return 0;
    }
    if (str_eq(line, "/help")) {
        show_help();
        return 1;
    }
    if (str_eq(line, "/cls")) {
        (void)sver_terminal_write_mode(g_window, TERM_ID, sver_cstr(""),
                                       SVER_TERMINAL_CLEAR);
        return 1;
    }
    if (str_eq(line, "/retry")) {
        if (!g_have_last) {
            write_str("[no message to retry]\n\n");
            return 1;
        }
        if (g_have_turn) {
            restore_turn_state();
        }
        write_str("[retry]\n");
        reply(g_last);
        return 1;
    }
    if (str_eq(line, "/reset")) {
        reset_chat((const char *)0);
        write_str("[conversation cleared]\n\n");
        show_status(0);
        return 1;
    }
    if (str_eq(line, "/greedy")) {
        g_greedy = !g_greedy;
        put_greedy_state();
        return 1;
    }
    remember_message(line, len);
    save_turn_state();
    reply(line);
    return 1;
}

int main(void) {
    g_window = sver_window_create_resizable(WIN_W, WIN_H, MIN_W, MIN_H,
                                            sver_cstr("USTM-1 Chat"));
    if (sver_is_error(g_window)) {
        (void)sver_console_write(sver_cstr("ustm-chat: cannot create window\n"));
        sver_exit(1u);
    }
    uint32_t desc[9];
    desc[0] = SVER_CONTROL_TERMINAL;
    desc[1] = TERM_ID;
    desc[2] = (8u << 16) | 8u;
    desc[3] = ((uint32_t)(WIN_H - 8 - STATUS_H - 4) << 16) | (uint32_t)(WIN_W - 16);
    desc[4] = 0u;
    desc[5] = 0u;
    desc[6] = 0u;
    desc[7] = SVER_ANCHOR_LEFT | SVER_ANCHOR_RIGHT | SVER_ANCHOR_TOP | SVER_ANCHOR_BOTTOM;
    desc[8] = 0u;
    if (sver_is_error(sver_control_set_desc(g_window, desc,
                                            sver_cstr("Type a message and press Enter")))) {
        sver_exit(1u);
    }
    (void)sver_control_focus(g_window, TERM_ID);

    cs_init(&g_st, g_kda_s, g_gqa_kv, CS_MAX_SEQ, SEED);
    write_str("USTM-1 is a 155,472-parameter toy tsundere language model.\n");
    write_str("It runs wholly on the guest CPU and can be wrong.\n");
    write_str("Type a message and press Enter. Esc stops a reply.\n");
    write_str("Commands: /help, /cls, /retry, /reset, /greedy, /quit.\n\n");
    write_prompt();

    show_status(0);

    char line[SVER_TERMINAL_LINE_MAX + 1];
    for (;;) {
        int changed = 0;
        if (g_pending_input) {
            g_pending_input = 0;
            uint32_t len = sver_terminal_read(g_window, TERM_ID, line,
                                              (uint32_t)sizeof(line));
            if (!sver_is_error(len)) {
                if (handle_line(line, len)) {
                    write_prompt();
                }
                changed = 1;
            }
        }
        uint32_t record[4];
        for (;;) {
            uint32_t got = sver_window_get_event(g_window, record);
            if (sver_is_error(got)) {
                sver_exit(1u);
            }
            if (got == 0u) {
                break;
            }
            if (record[0] == SVER_EVENT_CLOSE) {
                sver_exit(0u);
            }
            if (record[0] == SVER_EVENT_RESIZE) {
                resize_window(record[1], record[2], 0);
            }
            if (record[0] == SVER_EVENT_INPUT && record[1] == TERM_ID) {
                uint32_t len = sver_terminal_read(g_window, TERM_ID, line,
                                                  (uint32_t)sizeof(line));
                if (!sver_is_error(len)) {
                    if (handle_line(line, len)) {
                        write_prompt();
                    }
                    changed = 1;
                }
            }
        }
        if (changed && sver_is_error(sver_window_present(g_window))) {
            sver_exit(1u);
        }
        if (sver_is_error(sver_window_wait_event(g_window))) {
            sver_exit(1u);
        }
    }
}
