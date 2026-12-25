package dev.orbita.split;

import android.app.Activity;
import android.os.Bundle;
import android.view.View;
import android.widget.CheckBox;
import android.widget.EditText;
import android.widget.TextView;

/** Local estimates only. All calculations use integer cents. */
public final class SplitActivity extends Activity {
    private int people = 2;
    private EditText amount;
    private CheckBox tip;
    private TextView count;
    private TextView total;
    private TextView parts;

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        setContentView(R.layout.main);
        amount = (EditText) findViewById(R.id.amount);
        tip = (CheckBox) findViewById(R.id.tip);
        count = (TextView) findViewById(R.id.count);
        total = (TextView) findViewById(R.id.total);
        parts = (TextView) findViewById(R.id.parts);
        count.setText("2 people");
    }

    public void more(View view) {
        if (people < 20) people++;
        update();
    }

    public void less(View view) {
        if (people > 2) people--;
        update();
    }

    private void update() {
        count.setText(people + " people");
        if (amount.getText().length() > 0) split(null);
    }

    private int cents(String text) {
        int separator = -1;
        for (int i = 0; i < text.length(); i++) {
            char c = text.charAt(i);
            if (c == '.' || c == ',') {
                if (separator >= 0) return -1;
                separator = i;
            } else if (c < '0' || c > '9') return -1;
        }
        if (separator < 0) separator = text.length();
        if (separator == 0 || separator > 6) return -1;
        int base = Integer.parseInt(text.substring(0, separator)) * 100;
        if (separator == text.length()) return base;
        String digits = text.substring(separator + 1);
        if (digits.length() == 1) return base + 10 * Integer.parseInt(digits);
        if (digits.length() == 2) return base + Integer.parseInt(digits);
        return -1;
    }

    private String money(int cents) {
        StringBuilder result = new StringBuilder();
        result.append(cents / 100).append('.');
        int fraction = cents % 100;
        if (fraction < 10) result.append('0');
        return result.append(fraction).toString();
    }

    public void split(View view) {
        int bill = cents(amount.getText().toString());
        if (bill <= 0) {
            total.setText("Check the amount");
            parts.setText("Enter 0.01 to 999999.99");
            return;
        }
        if (tip.isChecked()) bill += (bill + 5) / 10;
        total.setText("Total " + money(bill));
        int each = bill / people;
        int extra = bill % people;
        StringBuilder summary = new StringBuilder();
        summary.append(people - extra).append(" × ").append(money(each));
        if (extra > 0) {
            summary.append(" + ").append(extra).append(" × ").append(money(each + 1));
        }
        parts.setText(summary.toString());
    }
}
