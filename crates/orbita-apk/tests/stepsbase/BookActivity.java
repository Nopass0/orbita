package dev.orbita.stepsbase;

import android.os.Bundle;
import android.widget.TextView;
import dev.orbita.reading.SectionActivity;

/** The nearest onCreate implementation for PageActivity. */
abstract class BookActivity extends SectionActivity {
    protected TextView progress;

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        setContentView(R.layout.main);
        progress = (TextView) findViewById(R.id.progress);
        progress.setText(Integer.toString(pages));
    }
}
