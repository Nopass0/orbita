package dev.orbita.notesize;

import android.app.Activity;
import android.content.SharedPreferences;
import android.os.Bundle;
import android.preference.PreferenceManager;
import android.view.View;
import android.widget.TextView;

/** Keep the last write until the next Application launch. */
@SuppressWarnings("deprecation")
public final class NotesizeActivity extends Activity {
    private TextView title;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        setContentView(R.layout.main);
        title = (TextView)findViewById(R.id.title);
        SharedPreferences settings = PreferenceManager.getDefaultSharedPreferences(this);
        String value = settings.getString("size", "missing");
        if ("18".equals(value)) {
            title.setText("Size restored");
        } else if ("22".equals(value)) {
            title.setText("Size accepted");
        } else {
            title.setText("Invalid value");
        }
    }

    public void save(View ignored) {
        PreferenceManager.getDefaultSharedPreferences(this)
                .edit().putString("size", "22").apply();
        title.setText("Saved 22");
    }

    public void damage(View ignored) {
        PreferenceManager.getDefaultSharedPreferences(this)
                .edit().putString("size", "bad").apply();
        title.setText("Saved invalid");
    }
}
