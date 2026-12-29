package dev.orbita.args;

import android.app.Activity;
import android.app.FragmentManager;
import android.os.Bundle;
import android.view.View;
import android.widget.Button;

@SuppressWarnings("deprecation")
public final class ArgsActivity extends Activity {
    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        setContentView(R.layout.host);
        if (state == null) {
            FragmentManager manager = getFragmentManager();
            ReaderFragment page = new ReaderFragment();
            Bundle data = new Bundle();
            data.putString("caption", "First");
            page.setArguments(data);
            // Both references must still identify the same Bundle.
            data.putString("caption", "Arguments ready");
            manager.beginTransaction().replace(R.id.host, page, "page").commit();
        }
    }

    public void next(View view) {
        ((Button) view).setText("Pressed");
    }
}
