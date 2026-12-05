/* The compiler's normal C main enters Rust's lang_start and Termination.
 * Orbita dispatches orb_main from the ELF header. runtime.c owns that entry. */
extern int main(int argc, char **argv);
int orb_app_main(void) {
    char *argv[] = {0};
    return main(0, argv);
}
