/* Host check of the constant nl_langinfo table. */
#include <assert.h>
#include <langinfo.h>
#include <string.h>

int main(void) {
    assert(strcmp(nl_langinfo(CODESET), "ANSI_X3.4-1968") == 0);
    assert(strcmp(nl_langinfo(D_T_FMT), "%a %b %e %H:%M:%S %Y") == 0);
    assert(strcmp(nl_langinfo(D_FMT), "%m/%d/%y") == 0);
    assert(strcmp(nl_langinfo(T_FMT), "%H:%M:%S") == 0);
    assert(strcmp(nl_langinfo(T_FMT_AMPM), "%I:%M:%S %p") == 0);
    assert(strcmp(nl_langinfo(AM_STR), "AM") == 0);
    assert(strcmp(nl_langinfo(PM_STR), "PM") == 0);
    assert(strcmp(nl_langinfo(DAY_1), "Sunday") == 0);
    assert(strcmp(nl_langinfo(DAY_7), "Saturday") == 0);
    assert(strcmp(nl_langinfo(ABDAY_2), "Mon") == 0);
    assert(strcmp(nl_langinfo(MON_1), "January") == 0);
    assert(strcmp(nl_langinfo(MON_12), "December") == 0);
    assert(strcmp(nl_langinfo(ABMON_5), "May") == 0);
    assert(strcmp(nl_langinfo(RADIXCHAR), ".") == 0);
    assert(strcmp(nl_langinfo(THOUSEP), "") == 0);
    assert(strcmp(nl_langinfo(YESEXPR), "^[yY]") == 0);
    assert(strcmp(nl_langinfo(NOEXPR), "^[nN]") == 0);
    assert(strcmp(nl_langinfo(YESSTR), "yes") == 0);
    assert(strcmp(nl_langinfo(NOSTR), "no") == 0);
    assert(strcmp(nl_langinfo(CRNCYSTR), "") == 0);
    assert(strcmp(nl_langinfo(ALT_DIGITS), "") == 0);
    assert(strcmp(nl_langinfo(ORBITA_NL_ITEM_COUNT), "") == 0);
    return 0;
}
