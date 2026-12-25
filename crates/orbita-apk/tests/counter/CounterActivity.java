package dev.orbita.counter;

import android.app.Activity;
import android.os.Bundle;
import android.view.Gravity;
import android.view.View;
import android.widget.Button;
import android.widget.LinearLayout;
import android.widget.TextView;

/** A standalone Android example with no Orbita-specific hooks or permissions. */
public final class CounterActivity extends Activity implements View.OnClickListener {
    private TextView total;
    private Button subtract;
    private int value;

    @Override
    protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        LinearLayout column = new LinearLayout(this);
        column.setOrientation(LinearLayout.VERTICAL);

        TextView title = new TextView(this);
        title.setText("Counter");
        title.setTextSize(23);
        title.setGravity(Gravity.CENTER);
        column.addView(title);

        total = new TextView(this);
        total.setTextSize(42);
        total.setGravity(Gravity.CENTER);
        column.addView(total);

        Button add = new Button(this);
        add.setText("+ 7");
        add.setOnClickListener(this);
        column.addView(add);

        subtract = new Button(this);
        subtract.setText("− 3");
        subtract.setOnClickListener(this);
        column.addView(subtract);

        setContentView(column);
        value = 20;
        refresh();
    }

    private void refresh() {
        total.setText(Integer.toString(value));
    }

    @Override
    public void onClick(View button) {
        if (button == subtract) {
            value -= 3;
        } else {
            value += 7;
        }
        refresh();
    }
}
