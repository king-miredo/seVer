/* USTM-1 chat: a desktop app for the 155,472-parameter tsundere model.
   One terminal control shows the transcript. Type a message and press Enter.
   /reset clears the conversation, /greedy toggles greedy decoding and /quit
   exits. Esc stops a reply. Closing the window exits. */

#include "sver.h"
#include "calcseek_engine.h"
#include <string.h>

#define WIN_W 480
#define WIN_H 320
#define TERM_ID 1
#define STATUS_H 22
#define STATUS_Y (WIN_H - STATUS_H)
#define TERM_H (WIN_H - 8 - STATUS_H - 4)
#define MAX_STEPS 48
#define SEED 0xCAFEBABEu

static uint32_t g_window;
static sver_draw_list draw_list;
static CalcSeekState g_st;
static float g_kda_s[6 * CS_N_Q_HEADS * CS_D_HEAD * CS_D_HEAD];
static uint32_t g_gqa_kv[2 * CS_MAX_SEQ * CS_N_KV_HEADS * CS_D_HEAD];
static int g_greedy;
static int g_pending_input;
static uint32_t g_busy_phase;

static void write_term(const char *text, uint32_t len) {
    sver_str str;
    str.ptr = text;
    str.len = len;
    (void)sver_terminal_write(g_window, TERM_ID, str);
}

static void write_str(const char *text) {
    write_term(text, (uint32_t)strlen(text));
}

/* Redraw the window surface. The bottom strip is under the terminal control,
   so the app owns it. While busy, the strip shows a moving block and a hint.
   The terminal control draws on top of the rest of the surface. */
static void show_status(int busy) {
    sver_draw_begin(&draw_list, g_window);
    sver_draw_fill(&draw_list, 0, 0, WIN_W, WIN_H, sver_gray(15));
    sver_draw_fill(&draw_list, 0, STATUS_Y, WIN_W, STATUS_H, sver_gray(14));
    if (busy) {
        g_busy_phase++;
        int32_t mark_x = 8 + (int32_t)(g_busy_phase % 4u) * 8;
        sver_draw_fill(&draw_list, 8, STATUS_Y + 7, 40, 8, sver_gray(12));
        sver_draw_fill(&draw_list, mark_x, STATUS_Y + 7, 8, 8, sver_gray(3));
        sver_draw_text(&draw_list, 56, STATUS_Y + 3, sver_gray(2),
                       sver_cstr("Generating - Esc stops"), 1);
    }
    if (sver_draw_submit(&draw_list) != 0u || sver_is_error(sver_window_present(g_window))) {
        sver_exit(1u);
    }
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

static void reset_chat(const char *why) {
    cs_reset(&g_st, SEED);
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

static void handle_line(char *line, uint32_t len) {
    while (len > 0 && (line[len - 1] == '\r' || line[len - 1] == '\n')) {
        len--;
    }
    line[len] = '\0';
    if (len == 0) {
        return;
    }
    if (str_eq(line, "/quit") || str_eq(line, "/exit")) {
        sver_exit(0u);
    }
    if (str_eq(line, "/reset")) {
        reset_chat((const char *)0);
        write_str("[conversation cleared]\n\n");
        return;
    }
    if (str_eq(line, "/greedy")) {
        g_greedy = !g_greedy;
        put_greedy_state();
        return;
    }
    reply(line);
}

int main(void) {
    g_window = sver_window_create(WIN_W, WIN_H, sver_cstr("USTM-1 Chat Ref"));
    if (sver_is_error(g_window)) {
        (void)sver_console_write(sver_cstr("ustm-chat-ref: cannot create window\n"));
        sver_exit(1u);
    }
    if (sver_is_error(sver_control_set(g_window, SVER_CONTROL_TERMINAL, TERM_ID, 8, 8,
                                       WIN_W - 16, TERM_H,
                                       sver_cstr("Type a message and press Enter")))) {
        sver_exit(1u);
    }
    (void)sver_control_focus(g_window, TERM_ID);

    cs_init(&g_st, g_kda_s, g_gqa_kv, CS_MAX_SEQ, SEED);
    write_str("USTM-1 is a 155,472-parameter toy tsundere language model.\n");
    write_str("It runs wholly on the guest CPU and can be wrong.\n");
    write_str("Type a message and press Enter. Esc stops a reply.\n");
    write_str("Commands: /reset, /greedy, /quit.\n\n");

    show_status(0);

    char line[SVER_TERMINAL_LINE_MAX + 1];
    for (;;) {
        int changed = 0;
        if (g_pending_input) {
            g_pending_input = 0;
            uint32_t len = sver_terminal_read(g_window, TERM_ID, line,
                                              (uint32_t)sizeof(line));
            if (!sver_is_error(len)) {
                handle_line(line, len);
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
            if (record[0] == SVER_EVENT_INPUT && record[1] == TERM_ID) {
                uint32_t len = sver_terminal_read(g_window, TERM_ID, line,
                                                  (uint32_t)sizeof(line));
                if (!sver_is_error(len)) {
                    handle_line(line, len);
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
