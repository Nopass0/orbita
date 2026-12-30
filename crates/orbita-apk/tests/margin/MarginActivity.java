package dev.orbita.margin;

import android.app.Activity;
import android.app.FragmentManager;
import android.os.Bundle;

@SuppressWarnings("deprecation")
public final class MarginActivity extends Activity {
    @Override protected void onCreate(Bundle state) {
        setTheme(android.R.style.Theme_Holo_Light);
        super.onCreate(state);
        setContentView(R.layout.host);
        if (state == null) {
            FragmentManager manager = getFragmentManager();
            SettingsFragment page = new SettingsFragment();
            manager.beginTransaction().replace(R.id.host, page, "page").commit();
        }
    }
}
