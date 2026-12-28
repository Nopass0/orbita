package dev.orbita.launchbase;

import android.app.Activity;
import android.content.SharedPreferences;
import android.os.Bundle;
import android.view.View;
import android.widget.TextView;

public final class PageActivity extends Activity {
    private int pages;
    private TextView progress;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        SharedPreferences journal = getSharedPreferences("ledger", MODE_PRIVATE);
        setTitle(journal.getString("owner", "Error"));
        // The first frame can show zero only if attach preceded onCreate,
        // both parent bodies ran and this is the first launch.
        pages = journal.getInt("order", 0) == 1234
                ? journal.getInt("launches", 0) - 1 : -1;
        setContentView(R.layout.main);
        progress = (TextView) findViewById(R.id.progress);
        progress.setText(Integer.toString(pages));
    }

    public void finished(View view) {
        pages++;
        progress.setText(Integer.toString(pages));
    }
}
