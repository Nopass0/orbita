package dev.orbita.readingmode;

import android.app.Activity;
import android.os.Bundle;
import android.view.View;
import android.widget.TextView;

public final class PreviewActivity extends Activity {
    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        setContentView(R.layout.preview);
        TextView label = (TextView) findViewById(R.id.preview);
        if (DisplayOptions.pageSize > 0) {
            label.setText(DisplayOptions.night ? DisplayOptions.nightTitle : DisplayOptions.dayTitle);
        } else {
            label.setText("Settings unavailable");
        }
    }

    public void done(View button) {
        finish();
    }
}
