#include <orbita.h>
int orb_app_main(void)
{
    unsigned char bytes[8] = {0x42,0x42,0x42,0x42,0x42,0x42,0x42,0x42};
    if (orb_stdin_read((void*)0, 0) != 0 || orb_stdin_pending() != 5) return 41;
    if (orb_stdin_read(bytes,2)!=2 || orb_stdin_pending()!=3) return 42;
    if (orb_stdin_read(bytes+2,6)!=3 || orb_stdin_pending()!=0) return 43;
    if (orb_stdin_read(bytes+5,1)!=-9 || orb_stdin_read(bytes+5,1)!=-9) return 44;
    if (bytes[0]!=0 || bytes[1]!=0x80 || bytes[2]!=13 || bytes[3]!=10 ||
        bytes[4]!=0xff || bytes[5]!=0x42) return 45;
    return orb_fs_write("/home/c-raw.bin", 15, bytes, 5);
}
