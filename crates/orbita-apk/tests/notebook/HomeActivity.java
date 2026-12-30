package dev.orbita.notebook;

import android.app.Activity;
import android.content.Intent;
import android.os.Bundle;
import android.view.View;
import android.widget.TextView;

public final class HomeActivity extends Activity {
    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        setContentView(R.layout.home);
        TextView status = (TextView) findViewById(R.id.status);
        status.setText(NotebookApplication.enabled && Defaults.revision == -1L
                ? "Private notebook" : "Settings unavailable");
    }

    public void settings(View button) {
        startActivity(new Intent(this, SettingsActivity.class));
    }
}
