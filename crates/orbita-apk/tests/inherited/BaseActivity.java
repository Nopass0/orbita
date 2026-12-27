package dev.orbita.inherited;

import android.app.Activity;
import android.os.Bundle;

/** Only the parent supplies the window title, making a skipped super call visible. */
class BaseActivity extends Activity {
    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        setTitle("Reading log");
    }
}
