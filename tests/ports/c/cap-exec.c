#include <stdio.h>
#include <sys/capability.h>

int orb_app_main(void)
{
    cap_t capabilities = cap_get_proc();
    if (capabilities == NULL) return 1;
    cap_flag_value_t value = CAP_CLEAR;
    if (cap_get_flag(capabilities, CAP_DAC_OVERRIDE, CAP_PERMITTED, &value) != 0
        || value != CAP_SET) return 2;
    if (cap_get_flag(capabilities, CAP_DAC_OVERRIDE, CAP_EFFECTIVE, &value) != 0
        || value != CAP_SET) return 3;
    if (cap_get_flag(capabilities, CAP_FOWNER, CAP_EFFECTIVE, &value) != 0
        || value != CAP_CLEAR) return 4;
    if (cap_get_flag(capabilities, CAP_DAC_OVERRIDE, CAP_INHERITABLE, &value) != 0
        || value != CAP_CLEAR) return 5;
    cap_free(capabilities);
    puts("cap-exec: file capabilities inherited as permitted and effective");
    return 0;
}
