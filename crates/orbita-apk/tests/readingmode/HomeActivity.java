package dev.orbita.readingmode;

import android.app.Activity;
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
    }

    public void preview(View button) {
        startActivity(new Intent(this, PreviewActivity.class));
    }

    public void evening(View button) {
        getSharedPreferences("display", MODE_PRIVATE).edit().putBoolean("night", true).apply();
        status.setText("Evening saved");
    }

    public void day(View button) {
        getSharedPreferences("display", MODE_PRIVATE).edit().putBoolean("night", false).apply();
        status.setText("Day saved");
    }
}
