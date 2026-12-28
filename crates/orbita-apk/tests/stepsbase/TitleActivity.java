package dev.orbita.reading;

import android.app.Activity;
import android.os.Bundle;

/** Skipping this onCreate loses the window title. */
abstract class TitleActivity extends Activity {
    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        setTitle("Reading log");
    }
}
