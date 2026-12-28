package dev.orbita.stepsbase;

import android.view.View;

/** No onCreate override. Only this screen owns the XML click handler. */
public final class PageActivity extends BookActivity {
    public void finished(View view) {
        pages++;
        progress.setText(Integer.toString(pages));
    }
}
