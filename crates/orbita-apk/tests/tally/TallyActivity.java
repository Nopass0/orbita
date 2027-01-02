package dev.orbita.tally;

import android.app.Activity;
import android.content.SharedPreferences;
import android.os.Bundle;
import android.view.Gravity;
import android.view.View;
import android.widget.Button;
import android.widget.LinearLayout;
import android.widget.TextView;

/** A private mutable Java model restored from Activity preferences. */
public final class TallyActivity extends Activity implements View.OnClickListener {
    private TallyState state;
    private SharedPreferences store;
    private TextView number;
    private Button increase;
    private Button decrease;

    @Override protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        store = getSharedPreferences("local", 0);
        state = new TallyState(store.getInt("value", 0));

        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setGravity(Gravity.CENTER);
        root.setBackgroundColor(0xff243d16);
        number = new TextView(this);
        number.setGravity(Gravity.CENTER);
        number.setTextColor(-1);
        root.addView(number);
        increase = addButton(root, "Increase");
        decrease = addButton(root, "Decrease");
        addButton(root, "Reset");
        setContentView(root);
        render();
    }

    private Button addButton(LinearLayout root, String label) {
        Button button = new Button(this);
        button.setText(label);
        button.setOnClickListener(this);
        root.addView(button, new LinearLayout.LayoutParams(-1, -2));
        return button;
    }

    @Override public void onClick(View sender) {
        if (sender == increase) state.increment();
        else if (sender == decrease) state.decrement();
        else state.reset();
        render();
    }

    private void render() {
        store.edit().putInt("value", state.current()).apply();
        number.setText(Integer.toString(state.current()));
    }
}

final class TallyState {
    private int count;

    public TallyState(int value) { count = Math.max(0, value); }

    public int current() { return count; }

    public void increment() {
        if (count < Integer.MAX_VALUE) count++;
    }

    public void decrement() {
        if (count > 0) count--;
    }

    public void reset() { count = 0; }
}
