/* Host check of strptime parsing and pointer/field handling. */
#include <assert.h>
#include <string.h>
#include <time.h>

static struct tm parse(const char *input, const char *format) {
    struct tm value;
    memset(&value, 0, sizeof value);
    char *end = strptime(input, format, &value);
    assert(end != NULL);
    assert(*end == '\0');
    return value;
}

int main(void) {
    struct tm value = parse("2024-02-29 12:34:56", "%Y-%m-%d %H:%M:%S");
    assert(value.tm_year == 124 && value.tm_mon == 1 && value.tm_mday == 29);
    assert(value.tm_hour == 12 && value.tm_min == 34 && value.tm_sec == 56);
    assert(value.tm_yday == 59 && value.tm_wday == 4);

    value = parse("Feb 29, 2024", "%b %e, %Y");
    assert(value.tm_mon == 1 && value.tm_mday == 29 && value.tm_year == 124);

    value = parse("Thursday February 29 2024", "%A %B %d %Y");
    assert(value.tm_wday == 4 && value.tm_mon == 1 && value.tm_mday == 29);

    value = parse("Thu Feb 29 12:34:56 2024", "%c");
    assert(value.tm_year == 124 && value.tm_mon == 1 && value.tm_mday == 29);
    assert(value.tm_hour == 12 && value.tm_min == 34 && value.tm_sec == 56);

    value = parse("07:05 PM", "%I:%M %p");
    assert(value.tm_hour == 19 && value.tm_min == 5);

    value = parse("12:00:00 AM", "%r");
    assert(value.tm_hour == 0);

    value = parse("00:00:00 12/31/69", "%T %D");
    assert(value.tm_year == 69 && value.tm_mon == 11 && value.tm_mday == 31);

    value = parse("2024-060", "%Y-%j");
    assert(value.tm_year == 124 && value.tm_yday == 59);

    value = parse("2024-02-29T01:02:03+0200", "%Y-%m-%dT%H:%M:%S%z");
    assert(value.tm_hour == 1 && value.tm_min == 2 && value.tm_sec == 3);

    value = parse("2024-02-29 UTC", "%F %Z");
    assert(value.tm_year == 124 && value.tm_mon == 1);

    value = parse("  7", " %d");
    assert(value.tm_mday == 7);

    value = parse("Mon", "%a");
    assert(value.tm_wday == 1);
    value = parse("7", "%u");
    assert(value.tm_wday == 0);
    value = parse("3", "%w");
    assert(value.tm_wday == 3);

    struct tm partial;
    memset(&partial, 0, sizeof partial);
    partial.tm_hour = 9;
    char *end = strptime("2024 trailing", "%Y", &partial);
    assert(end != NULL && strcmp(end, " trailing") == 0);
    assert(partial.tm_hour == 9);

    memset(&partial, 0, sizeof partial);
    assert(strptime("2024-13", "%Y-%m", &partial) == NULL);
    memset(&partial, 0, sizeof partial);
    assert(strptime("not-a-date", "%Y-%m-%d", &partial) == NULL);
    memset(&partial, 0, sizeof partial);
    assert(strptime("2024", "2025", &partial) == NULL);
    return 0;
}
