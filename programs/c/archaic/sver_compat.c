/* sver_compat.c - stubs for parts of Archaic that seVer does not use.
   seVer apps cannot replace their own ELF image while they run, so the
   upstream self-update (update.c) is not built. main.c also sets updon to 0,
   so the automatic update check never starts. */

#include "archaic.h"

char upd_msg[300];

int upd_run(char *wrp, char *prog) {
    (void)wrp;
    (void)prog;
    scopy(upd_msg, "updates are not available on seVer", (int)sizeof upd_msg);
    return U_ERR;
}
