package dev.orbita.sessionowner;

import android.app.Activity;
import android.os.Bundle;
import android.view.View;
import android.widget.TextView;

public final class SessionActivity extends Activity {
    private TextView status;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        setContentView(R.layout.session);
        status = (TextView) findViewById(R.id.status);
        status.setText(Session.current() == getApplicationContext() ? "Same application" : "No session");
    }

    public void close(View button) {
        Session.close();
        status.setText("Session closed");
    }

    public void closeAndReturn(View button) {
        Session.close();
        finish();
    }
}
