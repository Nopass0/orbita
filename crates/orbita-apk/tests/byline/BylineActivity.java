package dev.orbita.byline;

import android.app.Activity;
import android.app.FragmentManager;
import android.os.Bundle;

@SuppressWarnings("deprecation")
public final class BylineActivity extends Activity {
    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        setContentView(R.layout.host);
        if (state == null) {
            FragmentManager manager = getFragmentManager();
            ReaderFragment page = new ReaderFragment();
            manager.beginTransaction().replace(R.id.host, page, "page").commit();
        }
    }
}
