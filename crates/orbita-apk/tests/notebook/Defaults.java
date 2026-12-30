package dev.orbita.notebook;

import android.app.Application;

public class Defaults extends Application {
    public static int pageLimit;
    public static long revision;

    static {
        pageLimit = 42;
        revision = -1L;
    }
}
