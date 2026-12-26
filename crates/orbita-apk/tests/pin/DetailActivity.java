package dev.orbita.pin;

import android.app.Activity;
import android.os.Bundle;

public final class DetailActivity extends Activity {
    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        setContentView(R.layout.detail);
        findViewById(R.id.back).setOnClickListener(v -> finish());
    }
}
