/* Host check of getopt/getopt_long state and result handling. */
#include <assert.h>
#include <string.h>
#include <unistd.h>

static char program[] = "prog";

static void reset_options(void) {
    optind = 1;
    opterr = 0;
    optarg = 0;
    optopt = 0;
}

static void short_options(void) {
    char a[] = "-abc";
    char d[] = "-d";
    char value[] = "value";
    char operand[] = "operand";
    char *argv[] = {program, a, d, value, operand, 0};
    reset_options();
    assert(getopt(5, argv, "abcd:") == 'a');
    assert(getopt(5, argv, "abcd:") == 'b');
    assert(getopt(5, argv, "abcd:") == 'c');
    assert(getopt(5, argv, "abcd:") == 'd');
    assert(optarg != 0 && strcmp(optarg, "value") == 0);
    assert(getopt(5, argv, "abcd:") == -1);
    assert(optind == 4);

    char attached[] = "-dvalue";
    char *attached_argv[] = {program, attached, 0};
    reset_options();
    assert(getopt(2, attached_argv, "d:") == 'd');
    assert(optarg != 0 && strcmp(optarg, "value") == 0);

    char missing[] = "-z";
    char *missing_argv[] = {program, missing, 0};
    reset_options();
    assert(getopt(2, missing_argv, "z:") == '?');
    assert(optopt == 'z');

    char unknown[] = "-q";
    char *unknown_argv[] = {program, unknown, 0};
    reset_options();
    assert(getopt(2, unknown_argv, "a") == '?');
    assert(optopt == 'q');
}

static void optional_arguments(void) {
    char attached[] = "-xvalue";
    char *argv[] = {program, attached, 0};
    reset_options();
    assert(getopt(2, argv, "x::") == 'x');
    assert(optarg != 0 && strcmp(optarg, "value") == 0);

    char bare[] = "-x";
    char *bare_argv[] = {program, bare, 0};
    reset_options();
    assert(getopt(2, bare_argv, "x::") == 'x');
    assert(optarg == 0);
}

static void long_options(void) {
    static int verbose_flag;
    static const struct option options[] = {
        {"verbose", no_argument, &verbose_flag, 1},
        {"output", required_argument, 0, 'o'},
        {"level", optional_argument, 0, 'l'},
        {"length", required_argument, 0, 'n'},
        {0, 0, 0, 0},
    };
    char a[] = "--verbose";
    char b[] = "--output=file";
    char c[] = "--level=3";
    char d[] = "--lev";
    char stop[] = "--";
    char e[] = "-x";
    char *argv[] = {program, a, b, c, d, stop, e, 0};
    int index = -1;
    reset_options();
    verbose_flag = 0;
    assert(getopt_long(7, argv, "", options, &index) == 0);
    assert(verbose_flag == 1 && index == 0);
    assert(getopt_long(7, argv, "", options, &index) == 'o');
    assert(optarg != 0 && strcmp(optarg, "file") == 0 && index == 1);
    assert(getopt_long(7, argv, "", options, &index) == 'l');
    assert(optarg != 0 && strcmp(optarg, "3") == 0 && index == 2);
    assert(getopt_long(7, argv, "", options, &index) == 'l');
    assert(optarg == 0 && index == 2);
    assert(getopt_long(7, argv, "", options, &index) == -1);
    assert(optind == 6);

    char amb[] = "--le";
    char *amb_argv[] = {program, amb, 0};
    reset_options();
    assert(getopt_long(2, amb_argv, "", options, &index) == '?');

    char noarg[] = "--output";
    char *noarg_argv[] = {program, noarg, 0};
    reset_options();
    assert(getopt_long(2, noarg_argv, "", options, &index) == '?');

    char extra[] = "--verbose=1";
    char *extra_argv[] = {program, extra, 0};
    reset_options();
    assert(getopt_long(2, extra_argv, "", options, &index) == '?');
}

int main(void) {
    short_options();
    optional_arguments();
    long_options();
    return 0;
}
