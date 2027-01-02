package dev.orbita.stock;

import android.app.Activity;
import android.os.Bundle;
import android.view.View;
import android.widget.TextView;

import java.util.HashMap;
import java.util.Iterator;
import java.util.Map;

/** Ship one unit from every nonempty bin. Discard a bin when it becomes empty. */
public final class StockActivity extends Activity {
    private final Map<String, Integer> bins = new HashMap<>();
    private TextView title;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        setContentView(R.layout.main);
        title = (TextView) findViewById(R.id.title);
        fill(null);
    }

    public void fill(View button) {
        bins.put("A", 1);
        bins.put("B", 2);
        bins.put("C", 3);
        showCount();
    }

    public void ship(View button) {
        Iterator<Map.Entry<String, Integer>> cursor = bins.entrySet().iterator();
        while (cursor.hasNext()) {
            Map.Entry<String, Integer> bin = cursor.next();
            int rest = bin.getValue() - 1;
            if (rest == 0) {
                cursor.remove();
            } else {
                bin.setValue(rest);
            }
        }
        showCount();
    }

    public void clear(View button) {
        bins.keySet().clear();
        showCount();
    }

    private void showCount() {
        int count = 0;
        for (int remaining : bins.values()) {
            count += remaining;
        }
        title.setText("Bins " + bins.keySet().size() + "   Units " + count);
    }
}
