package dev.orbita.capture;

import android.app.Activity;
import android.os.Bundle;
import android.widget.Button;
import actions.Open;

public final class CaptureActivity extends Activity {
    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        Button button = new Button(this);
        button.setText("Ready");
        button.setOnClickListener(new Open(this));
        setContentView(button);
    }
}
