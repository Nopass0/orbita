#include <stdio.h>
#include <unistd.h>

int orb_app_main(void)
{
    uid_t real_uid = 0, effective_uid = 0, saved_uid = 0;
    gid_t real_gid = 0, effective_gid = 0, saved_gid = 0;
    if (getresuid(&real_uid, &effective_uid, &saved_uid) != 0
        || getresgid(&real_gid, &effective_gid, &saved_gid) != 0)
        return 1;
    if (real_uid != 0 || real_gid != 0
        || effective_uid != 1234 || saved_uid != 1234
        || effective_gid != 1234 || saved_gid != 1234)
        return 2;
    puts("setid exec: real=0 effective=1234 saved=1234");
    return 0;
}
