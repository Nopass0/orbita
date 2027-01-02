package dev.orbita.orders;

import android.app.Activity;
import android.os.Bundle;
import android.view.View;
import android.widget.TextView;

import java.util.ArrayList;
import java.util.Collection;
import java.util.HashMap;
import java.util.List;
import java.util.ListIterator;
import java.util.Map;

/** Track the number of steps remaining in each active order. */
public final class OrdersActivity extends Activity {
    private final List<Integer> queue = new ArrayList<>();
    private TextView title;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        setContentView(R.layout.main);
        title = (TextView) findViewById(R.id.title);
        fill(null);
    }

    public void fill(View button) {
        Map<String, Integer> orders = new HashMap<>();
        orders.put("A", 1);
        orders.put("B", 2);
        orders.put("C", 3);
        orders.put("D", 4);
        ArrayList<Integer> requested = new ArrayList<>(orders.values());
        orders.clear();
        queue.clear();
        queue.addAll(requested);
        showCount();
    }

    public void advance(View button) {
        ListIterator<Integer> cursor = queue.listIterator(queue.size());
        while (cursor.hasPrevious()) {
            int steps = cursor.previous();
            if (steps == 1) {
                cursor.remove();
            } else {
                cursor.set(steps - 1);
            }
        }
        showCount();
    }

    public void clear(View button) {
        Collection<Integer> pending = new ArrayList<>(queue);
        queue.removeAll(pending);
        showCount();
    }

    private void showCount() {
        Object[] steps = queue.toArray(new Object[0]);
        int total = 0;
        for (Object value : steps) {
            total += (Integer) value;
        }
        title.setText("Orders " + steps.length + "   Steps " + total);
    }
}
