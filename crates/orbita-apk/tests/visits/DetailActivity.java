package dev.orbita.visits;

import android.app.Activity;
import android.os.Bundle;
import android.view.View;

public final class DetailActivity extends Activity {
    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        setContentView(R.layout.detail);
    }

    public void leave(View view) {
        finish();
    }

    @Override protected void onDestroy() {
        super.onDestroy();
    }
}
