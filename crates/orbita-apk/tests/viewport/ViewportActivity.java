package dev.orbita.viewport;

import android.app.Activity;
import android.content.res.Configuration;
import android.os.Bundle;
import android.util.DisplayMetrics;
import android.widget.Button;
import android.widget.LinearLayout;
import android.widget.TextView;

/** Observe the Activity viewport, including changes between taps. */
public final class ViewportActivity extends Activity {
    @Override protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        LinearLayout column = new LinearLayout(this);
        column.setOrientation(LinearLayout.VERTICAL);
        TextView output = new TextView(this);
        Button refresh = new Button(this);
        refresh.setText("Refresh");
        refresh.setOnClickListener(v -> output.setText(inspect()));
        column.addView(output);
        column.addView(refresh);
        setContentView(column);
        output.setText(inspect());
    }

    private String inspect() {
        DisplayMetrics m = getResources().getDisplayMetrics();
        Configuration c = getResources().getConfiguration();
        String orientation = c.orientation == Configuration.ORIENTATION_LANDSCAPE
                ? "Landscape" : "Portrait";
        String mode = (c.uiMode & Configuration.UI_MODE_NIGHT_MASK) == Configuration.UI_MODE_NIGHT_YES
                ? "Dark" : "Light";
        return m.widthPixels + " × " + m.heightPixels + " px"
                + "\n" + c.screenWidthDp + " × " + c.screenHeightDp + " dp"
                + "\n" + m.densityDpi + " dpi"
                + "\n48 dp = " + Math.round(48 * m.density) + " px"
                + "\n" + orientation + " · " + mode + "\n" + c.locale.toLanguageTag();
    }
}
