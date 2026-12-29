package dev.orbita.shade;

import android.app.Activity;
import android.content.SharedPreferences;
import android.os.Bundle;
import android.view.View;
import android.widget.TextView;

/** Show the active window colors and measure a real resource on each launch. */
public final class ShadeActivity extends Activity {
    private TextView title;

    @Override protected void onCreate(Bundle state) {
        SharedPreferences prefs = getSharedPreferences("appearance", MODE_PRIVATE);
        boolean day = prefs.getBoolean("day", false);
        setTheme(day ? R.style.Day : R.style.Night);
        super.onCreate(state);
        setContentView(R.layout.main);
        title = (TextView) findViewById(R.id.title);
        title.setText(day ? "Light" : "Dark");
        TextView metrics = (TextView) findViewById(R.id.metrics);
        int size = getResources().getDimensionPixelSize(R.dimen.edge);
        int offset = getResources().getDimensionPixelOffset(R.dimen.head);
        metrics.setText(size + " / " + offset + " px");
    }

    public void light(View button) {
        getSharedPreferences("appearance", MODE_PRIVATE).edit().putBoolean("day", true).apply();
        title.setText("Light saved");
    }

    public void dark(View button) {
        getSharedPreferences("appearance", MODE_PRIVATE).edit().putBoolean("day", false).apply();
        title.setText("Dark saved");
    }
}
