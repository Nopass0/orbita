package dev.orbita.toolbar;

import android.app.Activity;
import android.app.FragmentManager;
import android.os.Bundle;
import android.view.View;
import android.widget.Button;

@SuppressWarnings("deprecation")
public final class ToolbarActivity extends Activity {
    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        setContentView(R.layout.host);
        if (state == null) {
            FragmentManager manager = getFragmentManager();
            ReaderFragment page = new ReaderFragment();
            manager.beginTransaction().replace(R.id.host, page, "page").commit();
        }
    }

    public void next(View view) {
        ((Button) view).setText("Tapped page");
    }
}
