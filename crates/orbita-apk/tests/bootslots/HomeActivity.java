package dev.orbita.bootslots;

import android.app.Activity;
import android.content.Context;
import android.os.Bundle;
import android.view.View;
import android.widget.TextView;

public final class HomeActivity extends Activity {
    private TextView status;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        setContentView(R.layout.home);
        status = (TextView) findViewById(R.id.status);
        refresh(null);
    }

    public void refresh(View button) {
        Context current = Session.current();
        status.setText(current == null ? "No session" : current.getPackageName());
    }

    public void clear(View button) {
        Session.close();
        refresh(button);
    }

    public void open(View button) {
        Session.open(getApplicationContext());
        refresh(button);
    }
}
