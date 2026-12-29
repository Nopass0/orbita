package dev.orbita.defaults;

import android.app.Activity;
import android.content.SharedPreferences;
import android.os.Bundle;
import android.preference.PreferenceManager;
import android.view.View;
import android.widget.TextView;

/** Read each edit through the other API for the same named private store. */
@SuppressWarnings("deprecation")
public final class DefaultsActivity extends Activity {
    private TextView title;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        setContentView(R.layout.main);
        title = (TextView) findViewById(R.id.title);
        SharedPreferences prefs = getSharedPreferences("dev.orbita.defaults_preferences", MODE_PRIVATE);
        title.setText(prefs.getString("choice", prefs.getString("boot", "No app")));
    }

    public void remember(View button) {
        PreferenceManager.getDefaultSharedPreferences(this)
                .edit().putString("choice", "Blue selected").apply();
        SharedPreferences prefs = getSharedPreferences("dev.orbita.defaults_preferences", MODE_PRIVATE);
        title.setText(prefs.getString("choice", "Save failed"));
    }

    public void reset(View button) {
        getSharedPreferences("dev.orbita.defaults_preferences", MODE_PRIVATE)
                .edit().remove("choice").apply();
        SharedPreferences prefs = PreferenceManager.getDefaultSharedPreferences(this);
        title.setText(prefs.getString("choice", prefs.getString("boot", "No app")));
    }
}
