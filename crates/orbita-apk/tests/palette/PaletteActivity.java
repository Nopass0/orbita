package dev.orbita.palette;

import android.app.Activity;
import android.os.Bundle;
import android.view.View;
import android.widget.TextView;

/** Edits affect only the array returned by this particular call. */
public final class PaletteActivity extends Activity {
    private TextView title;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        setContentView(R.layout.main);
        title = (TextView) findViewById(R.id.title);
        String[] names = getResources().getStringArray(R.array.tones);
        title.setText(names[0]);
    }

    public void edit(View ignored) {
        String[] names = getResources().getStringArray(R.array.tones);
        names[0] = "Custom";
        String[] original = getResources().getStringArray(R.array.tones);
        title.setText(names[0] + "/" + original[0]);
    }

    public void last(View ignored) {
        String[] names = getResources().getStringArray(R.array.tones);
        title.setText(names[names.length - 1]);
    }
}
