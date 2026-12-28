package dev.orbita.launchcount;

import android.app.Activity;
import android.content.SharedPreferences;
import android.os.Bundle;
import android.view.View;
import android.widget.TextView;

public final class CountActivity extends Activity {
    private TextView count;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        SharedPreferences log = getSharedPreferences("log", MODE_PRIVATE);
        setTitle(log.getString("owner", "Missing application"));
        setContentView(R.layout.main);
        count = (TextView) findViewById(R.id.count);
        count.setText(Integer.toString(log.getInt("count", -1)));
    }

    public void reset(View view) {
        getSharedPreferences("log", MODE_PRIVATE).edit().putInt("count", 0).apply();
        count.setText("0");
    }
}
