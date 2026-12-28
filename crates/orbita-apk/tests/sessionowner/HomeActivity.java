package dev.orbita.sessionowner;

import android.app.Activity;
import android.content.Context;
import android.content.Intent;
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

    public void inspect(View button) {
        startActivity(new Intent(this, SessionActivity.class));
    }

    public void open(View button) {
        Session.open(getApplicationContext());
        refresh(button);
    }
}
