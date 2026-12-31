#include "routing.h"

// The dictionary tool and the CLI use the same context checks as a key probe.
extern "C" unsigned inkflow_probe(const char *name, unsigned state, unsigned plain,
                                   const uint64_t *continuation) {
    ShortcutState here{bool(state&1),bool(state&2),bool(state&4),bool(state&8),continuation};
    auto selected=chooseBinding(name,here,!(state&16),state&32,plain);
    if (selected=="reselect") return INK_RESTORE;
    return here.action(commandKind(selected),plain,!(state&16),state&32,actionNumber(selected));
}
