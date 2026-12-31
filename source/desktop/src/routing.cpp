#include "../../engine/routing.h"

// A synthetic field needs no window or keyboard state. The caller supplies
// the memory value for one application, never an operating system handle.
struct ProbeMemory {
    unsigned value;
    bool preferred(const ModeRule &rule, const std::string &) const {
        return value ? value == 2 : rule.passthrough;
    }
};
extern "C" unsigned inkflow_mode(const char *policy, unsigned field, unsigned memory,
                                  bool smart, bool remember, bool direct) {
    const auto choice = chooseMode("probe", static_cast<InputField>(field), policy,
                                   smart, remember, direct, ProbeMemory{memory});
    return unsigned(choice.passthrough) | (unsigned(choice.remember) << 1);
}
