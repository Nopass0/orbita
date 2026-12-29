package dev.orbita.logbook;

import android.app.Application;
import android.content.SharedPreferences;
import android.preference.PreferenceManager;
import android.util.Log;

/** Clear the per-launch flag before opening the screen. */
@SuppressWarnings("deprecation")
public final class LogbookApplication extends Application {
    @Override public void onCreate() {
        super.onCreate();
        SharedPreferences settings = PreferenceManager.getDefaultSharedPreferences(this);
        Log.d("Logbook", "Starting a session");
        settings.edit().putBoolean("written", false).apply();
    }
}
