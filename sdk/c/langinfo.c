/* Constant C-locale langinfo data. */
#include <langinfo.h>

static char ascii_codeset[] = "ANSI_X3.4-1968";
static char date_time[] = "%a %b %e %H:%M:%S %Y";
static char date[] = "%m/%d/%y";
static char time_only[] = "%H:%M:%S";
static char time_ampm[] = "%I:%M:%S %p";
static char am[] = "AM";
static char pm[] = "PM";
static char empty[] = "";
static char radix[] = ".";
static char yes_expression[] = "^[yY]";
static char no_expression[] = "^[nN]";
static char yes_word[] = "yes";
static char no_word[] = "no";

static char *const full_days[7] = {
    "Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday",
};
static char *const short_days[7] = {
    "Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat",
};
static char *const full_months[12] = {
    "January", "February", "March", "April", "May", "June",
    "July", "August", "September", "October", "November", "December",
};
static char *const short_months[12] = {
    "Jan", "Feb", "Mar", "Apr", "May", "Jun",
    "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
};

char *nl_langinfo(nl_item item) {
    if (item >= DAY_1 && item <= DAY_7) return full_days[item - DAY_1];
    if (item >= ABDAY_1 && item <= ABDAY_7) return short_days[item - ABDAY_1];
    if (item >= MON_1 && item <= MON_12) return full_months[item - MON_1];
    if (item >= ABMON_1 && item <= ABMON_12) return short_months[item - ABMON_1];
    switch (item) {
        case CODESET: return ascii_codeset;
        case D_T_FMT: return date_time;
        case D_FMT: return date;
        case T_FMT: return time_only;
        case T_FMT_AMPM: return time_ampm;
        case AM_STR: return am;
        case PM_STR: return pm;
        case RADIXCHAR: return radix;
        case THOUSEP: return empty;
        case YESEXPR: return yes_expression;
        case NOEXPR: return no_expression;
        case YESSTR: return yes_word;
        case NOSTR: return no_word;
        case CRNCYSTR:
        case ERA:
        case ERA_D_FMT:
        case ERA_D_T_FMT:
        case ERA_T_FMT:
        case ALT_DIGITS:
        default:
            return empty;
    }
}
