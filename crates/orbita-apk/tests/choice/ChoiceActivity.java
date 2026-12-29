package dev.orbita.choice;

import android.app.Activity;
import android.app.FragmentManager;
import android.os.Bundle;
import android.view.View;
import android.widget.Button;
import pages.Page;

@SuppressWarnings("deprecation")
public final class ChoiceActivity extends Activity {
    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        setContentView(R.layout.host);
        if (state == null) {
            FragmentManager manager = getFragmentManager();
            Bundle data = getIntent().getExtras();
            Page page;
            if (data != null) {
                page = new Page();
                page.setArguments(data);
            } else {
                page = new Page();
            }
            manager.beginTransaction().replace(R.id.host, page, "page").commit();
        }
    }

    public void next(View view) {
        ((Button) view).setText("Pressed");
    }
}
