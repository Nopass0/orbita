package dev.orbita.readingmode;

import android.content.Context;
import android.content.SharedPreferences;
import android.os.Build;

/** Loaded on the first preview, with values kept until the process ends. */
public final class DisplayOptions {
    public static boolean night;
    public static int pageSize;
    public static String dayTitle;
    public static String nightTitle;
    private static boolean defaultNight;

    static {
        defaultNight = false;
        night = false;
        pageSize = Build.VERSION.SDK_INT < 29 ? 32 : 48;
        dayTitle = "Day reading";
        nightTitle = "Quiet evening";
        if (ReadingModeApplication.current != null) {
            SharedPreferences prefs = ReadingModeApplication.current
                    .getSharedPreferences("display", Context.MODE_PRIVATE);
            night = defaultNight || prefs.getBoolean("night", false);
        }
    }

    private DisplayOptions() {}
}
