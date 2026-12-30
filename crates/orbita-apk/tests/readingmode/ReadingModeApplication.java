package dev.orbita.readingmode;

import android.app.Application;
import android.content.Context;

public final class ReadingModeApplication extends Application {
    public static volatile Context current;

    @Override public void onCreate() {
        current = getApplicationContext();
        super.onCreate();
    }
}
