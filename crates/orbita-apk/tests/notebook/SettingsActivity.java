package dev.orbita.notebook;

import android.app.Activity;
import android.os.Bundle;
import android.view.View;
import android.widget.TextView;

public final class SettingsActivity extends Activity {
    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        setContentView(R.layout.settings);
        TextView limit = (TextView) findViewById(R.id.limit);
        limit.setText(NotebookApplication.enabled ? String.valueOf(Defaults.pageLimit) : "Disabled");
    }

    public void close(View button) {
        finish();
    }
}
