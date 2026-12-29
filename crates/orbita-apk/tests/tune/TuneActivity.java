package dev.orbita.tune;

import android.app.Activity;
import android.content.SharedPreferences;
import android.os.Bundle;
import android.preference.PreferenceManager;
import android.view.View;
import android.widget.TextView;

/** Duplicate registrations must not duplicate callbacks. */
@SuppressWarnings("deprecation")
public final class TuneActivity extends Activity
        implements SharedPreferences.OnSharedPreferenceChangeListener {
    private TextView title;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        setContentView(R.layout.main);
        title = (TextView)findViewById(R.id.title);
        SharedPreferences settings = PreferenceManager.getDefaultSharedPreferences(this);
        settings.registerOnSharedPreferenceChangeListener(this);
        settings.registerOnSharedPreferenceChangeListener(this);
        title.setText(settings.getBoolean("notified", false) ? "Already heard" : "Waiting");
    }

    public void save(View ignored) {
        title.setText("Same value");
        PreferenceManager.getDefaultSharedPreferences(this)
                .edit().putString("theme", "dark").apply();
    }

    public void stop(View ignored) {
        SharedPreferences settings = PreferenceManager.getDefaultSharedPreferences(this);
        settings.unregisterOnSharedPreferenceChangeListener(this);
        settings.unregisterOnSharedPreferenceChangeListener(this);
        title.setText("Unsubscribed");
        settings.edit().putString("theme", "light").apply();
    }

    @Override public void onSharedPreferenceChanged(SharedPreferences settings, String key) {
        if ("theme".equals(key)) {
            title.setText("Theme changed");
            settings.edit().putBoolean("notified", true).apply();
        } else if ("notified".equals(key)) {
            title.setText(settings.getBoolean("notified", false) ? "Heard twice" : "Incomplete");
        }
    }
}
