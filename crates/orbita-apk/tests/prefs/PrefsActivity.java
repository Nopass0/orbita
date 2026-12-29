package dev.orbita.prefs;

import android.app.Activity;
import android.content.SharedPreferences;
import android.os.Bundle;
import android.preference.PreferenceManager;
import android.widget.TextView;

/** Read the same private preference represented by the XML list. */
@SuppressWarnings("deprecation")
public final class PrefsActivity extends Activity {
    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        SharedPreferences store = PreferenceManager.getDefaultSharedPreferences(this);
        TextView text = new TextView(this);
        text.setText(store.getString("font", "medium"));
        setContentView(text);
    }
}
