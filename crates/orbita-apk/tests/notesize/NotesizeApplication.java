package dev.orbita.notesize;

import android.app.Application;
import android.content.SharedPreferences;
import android.preference.PreferenceManager;
import android.util.Log;

/** Recover only from a malformed font size. */
@SuppressWarnings("deprecation")
public final class NotesizeApplication extends Application {
    @Override public void onCreate() {
        super.onCreate();
        SharedPreferences settings = PreferenceManager.getDefaultSharedPreferences(this);
        String value = settings.getString("size", "bad");
        try {
            Integer.parseInt(value);
        } catch (NumberFormatException ignored) {
            settings.edit().putString("size", "18").apply();
        }
        Log.d("Size", "Checked");
    }
}
