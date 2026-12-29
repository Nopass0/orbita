package dev.orbita.defaults;

import android.app.Application;
import android.preference.PreferenceManager;

/** Write an initial value before Android creates the Activity. */
@SuppressWarnings("deprecation")
public final class DefaultsApplication extends Application {
    @Override public void onCreate() {
        super.onCreate();
        PreferenceManager.getDefaultSharedPreferences(this)
                .edit().putString("boot", "App ready").apply();
    }
}
