package dev.orbita.tint;

import android.app.Activity;
import android.os.Bundle;
import android.text.SpannableString;
import android.text.Spanned;
import android.text.style.ForegroundColorSpan;
import android.view.View;
import android.widget.Button;
import android.widget.LinearLayout;
import android.widget.TextView;
import android.widget.Toast;

/** Two untrusted color spans inside the app's own toast. */
public final class TintActivity extends Activity implements View.OnClickListener {
    @Override protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        LinearLayout column = new LinearLayout(this);
        column.setOrientation(LinearLayout.VERTICAL);
        TextView title = new TextView(this);
        title.setText("Мята и терракота");
        Button show = new Button(this);
        show.setText("Показать цвета");
        show.setOnClickListener(this);
        column.addView(title);
        column.addView(show);
        setContentView(column);
    }

    @Override public void onClick(View view) {
        SpannableString line = new SpannableString("Мята · Терракота");
        line.setSpan(new ForegroundColorSpan(0xff66e9ca), 0, 4, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
        line.setSpan(new ForegroundColorSpan(0xffffad79), 7, line.length(), Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
        Toast.makeText(this, line, Toast.LENGTH_LONG).show();
    }
}
