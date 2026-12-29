package dev.orbita.logbook;

import android.app.Activity;
import android.content.SharedPreferences;
import android.os.Bundle;
import android.preference.PreferenceManager;
import android.util.Log;
import android.view.View;
import android.widget.TextView;

/** Set the flag only when Android accepts the debug message. */
@SuppressWarnings("deprecation")
public final class LogbookActivity extends Activity {
    private TextView title;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        setContentView(R.layout.main);
        title = (TextView)findViewById(R.id.title);
        SharedPreferences settings = PreferenceManager.getDefaultSharedPreferences(this);
        title.setText(settings.getBoolean("written", true) ? "No initial flag" : "Ready to write");
    }

    public void record(View ignored) {
        int accepted = Log.d(null, "New note");
        if (accepted > 0) {
            PreferenceManager.getDefaultSharedPreferences(this)
                    .edit().putBoolean("written", true).apply();
            title.setText("Note saved");
        } else {
            title.setText("Note rejected");
        }
    }

    public void check(View ignored) {
        SharedPreferences settings = PreferenceManager.getDefaultSharedPreferences(this);
        title.setText(settings.getBoolean("written", false) ? "Note found" : "No notes");
    }
}
