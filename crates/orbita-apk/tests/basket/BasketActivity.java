package dev.orbita.basket;

import android.app.Activity;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.os.Bundle;
import android.view.View;
import android.widget.TextView;
import android.widget.Toast;

/** A small local shopping list. Select items and hold the sum to copy. */
public final class BasketActivity extends Activity
        implements View.OnClickListener, View.OnLongClickListener {
    private int count;
    private int sum;
    private TextView result;

    protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        setContentView(R.layout.main);
        result = (TextView) findViewById(R.id.result);
        result.setOnLongClickListener(this);
        findViewById(R.id.bread).setOnClickListener(this);
        findViewById(R.id.apples).setOnClickListener(this);
        findViewById(R.id.beans).setOnClickListener(this);
        findViewById(R.id.carrots).setOnClickListener(this);
        findViewById(R.id.tea).setOnClickListener(this);
        findViewById(R.id.water).setOnClickListener(this);
        findViewById(R.id.coffee).setOnClickListener(this);
        findViewById(R.id.juice).setOnClickListener(this);
        findViewById(R.id.reset).setOnClickListener(this);
        update();
    }

    public void onClick(View selected) {
        int price = Price.of(selected.getId());
        if (price == 0) {
            count = 0;
            sum = 0;
        } else if (count < 99) {
            count++;
            sum += price;
        }
        update();
    }

    private void update() {
        result.setText(getString(R.string.summary, count, sum));
    }

    public boolean onLongClick(View selected) {
        ClipboardManager local = (ClipboardManager) getSystemService(CLIPBOARD_SERVICE);
        local.setPrimaryClip(ClipData.newPlainText(getString(R.string.name), result.getText()));
        Toast.makeText(getApplicationContext(), R.string.copied, Toast.LENGTH_SHORT).show();
        return true;
    }
}

final class Price {
    static int of(int id) {
        if (id == R.id.bread) return 2;
        if (id == R.id.apples) return 5;
        if (id == R.id.beans) return 3;
        if (id == R.id.carrots) return 4;
        if (id == R.id.tea) return 8;
        if (id == R.id.water) return 1;
        if (id == R.id.coffee) return 12;
        if (id == R.id.juice) return 6;
        return 0;
    }
}
