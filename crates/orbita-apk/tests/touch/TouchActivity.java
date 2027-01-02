package dev.orbita.touch;

import android.app.Activity;
import android.os.Bundle;
import android.view.View;
import android.widget.Button;
import android.widget.LinearLayout;
import android.widget.TextView;

/** A drawing surface and a normal button share one vertical Android layout. */
public final class TouchActivity extends Activity implements View.OnClickListener {
    private InkView ink;

    @Override protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setBackgroundColor(0xff111d30);
        TextView title = new TextView(this);
        title.setTextColor(0xfff3f6ff);
        title.setTextSize(26f);
        title.setText("Ink");
        root.addView(title);
        TextView subtitle = new TextView(this);
        subtitle.setTextColor(0xffb2c3de);
        subtitle.setTextSize(15f);
        subtitle.setText("Draw a line or tap to move the dot");
        root.addView(subtitle);
        ink = new InkView(this);
        float density = getResources().getDisplayMetrics().density;
        LinearLayout.LayoutParams params =
            new LinearLayout.LayoutParams(-1, Math.round(252 * density));
        params.topMargin = Math.round(12 * density);
        root.addView(ink, params);
        Button clear = new Button(this);
        clear.setText("Clear");
        clear.setOnClickListener(this);
        root.addView(clear);
        setContentView(root);
    }

    @Override public void onClick(View button) {
        ink.clear();
    }
}
