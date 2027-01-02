package dev.orbita.trains;

import android.app.Activity;
import android.os.Bundle;
import android.view.View;
import android.widget.TextView;

import java.util.Arrays;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;

/** Departure order is independent of the train number. */
public final class TrainsActivity extends Activity {
    private final Map<String, String> departures = new LinkedHashMap<>();
    private Set<String> express;
    private TextView title;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        setContentView(R.layout.main);
        title = (TextView) findViewById(R.id.title);
        fill(null);
    }

    public void fill(View button) {
        String[] cities = {
            "Oak", "Dune", "Bay", "Lake", "Pines", "Cape", "Port",
            "Field", "Mill", "Wood", "Grove", "Hill", "Cloud"
        };
        List<String> stops = Arrays.asList(cities);
        cities[0] = "Bay";
        stops.set(1, "Vale");
        express = new HashSet<>(stops);
        departures.clear();
        departures.put("D4", "Dune");
        departures.put("A1", "Park");
        departures.put("C8", stops.get(0));
        departures.put("D4", cities[1]);
        updateTitle();
    }

    public void next(View button) {
        if (!departures.isEmpty()) {
            String id = departures.keySet().iterator().next();
            departures.remove(id);
        }
        updateTitle();
    }

    public void clear(View button) {
        departures.clear();
        updateTitle();
    }

    private void updateTitle() {
        if (departures.isEmpty()) {
            title.setText("No departures");
            return;
        }
        String id = departures.keySet().iterator().next();
        String city = departures.get(id);
        String kind = express.contains(city) ? "Express" : "Local";
        title.setText(id + "   " + city + "   " + kind);
    }
}
