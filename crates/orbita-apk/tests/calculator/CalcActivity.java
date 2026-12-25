package dev.orbita.calculator;

import android.app.Activity;
import android.os.Bundle;
import android.view.View;
import android.widget.TextView;

/** Plain Android integer calculator. No permissions, native code or special runtime hooks. */
public final class CalcActivity extends Activity implements View.OnClickListener {
    private TextView display;
    private TextView hint;
    private int value;
    private int first;
    private int operation;
    private boolean fresh;

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        setContentView(R.layout.main);
        setTitle(R.string.name);
        display = (TextView) findViewById(R.id.display);
        hint = (TextView) findViewById(R.id.hint);
        bind(R.id.ac);
        bind(R.id.clear);
        bind(R.id.sign);
        bind(R.id.divide);
        bind(R.id.seven);
        bind(R.id.eight);
        bind(R.id.nine);
        bind(R.id.multiply);
        bind(R.id.four);
        bind(R.id.five);
        bind(R.id.six);
        bind(R.id.minus);
        bind(R.id.one);
        bind(R.id.two);
        bind(R.id.three);
        bind(R.id.plus);
        bind(R.id.zero);
        bind(R.id.erase);
        bind(R.id.equal);
        reset(R.string.ready);
    }

    private void bind(int id) {
        findViewById(id).setOnClickListener(this);
    }

    private void reset(int message) {
        operation = 0;
        first = 0;
        value = 0;
        fresh = true;
        hint.setText(message);
    }

    private void digit(int n) {
        if (fresh) {
            value = 0;
            fresh = false;
            if (operation == 0) hint.setText(R.string.ready);
        }
        int next = value < 0 ? value * 10 - n : value * 10 + n;
        if (next < -30000 || next > 30000) {
            hint.setText(R.string.limit);
        } else {
            value = next;
        }
    }

    private void calculate(int next) {
        // Bound both operands before multiplying. A result may be larger
        // than an operand, but will still fit in a signed Java int.
        if (value < -30000 || value > 30000) {
            reset(R.string.limit);
            return;
        }
        if (operation != 0) {
            if (operation == R.id.plus) value = first + value;
            if (operation == R.id.minus) value = first - value;
            if (operation == R.id.multiply) value = first * value;
            if (operation == R.id.divide) {
                if (value == 0) {
                    reset(R.string.error);
                    return;
                }
                value = first / value;
            }
        }
        if (next != R.id.equal && (value < -30000 || value > 30000)) {
            reset(R.string.limit);
            return;
        }
        first = value;
        fresh = true;
        operation = next;
        if (next == R.id.plus) hint.setText(R.string.add);
        if (next == R.id.minus) hint.setText(R.string.subtract);
        if (next == R.id.multiply) hint.setText(R.string.product);
        if (next == R.id.divide) hint.setText(R.string.quotient);
        if (next == R.id.equal) {
            operation = 0;
            hint.setText(R.string.result);
        }
    }

    @Override
    public void onClick(View view) {
        int id = view.getId();
        if (id == R.id.ac) reset(R.string.ready);
        else if (id == R.id.clear) {
            value = 0;
            fresh = true;
        } else if (id == R.id.sign) value = -value;
        else if (id == R.id.erase) value /= 10;
        else if (id == R.id.zero) digit(0);
        else if (id == R.id.one) digit(1);
        else if (id == R.id.two) digit(2);
        else if (id == R.id.three) digit(3);
        else if (id == R.id.four) digit(4);
        else if (id == R.id.five) digit(5);
        else if (id == R.id.six) digit(6);
        else if (id == R.id.seven) digit(7);
        else if (id == R.id.eight) digit(8);
        else if (id == R.id.nine) digit(9);
        else calculate(id);
        display.setText(Integer.toString(value));
    }
}
