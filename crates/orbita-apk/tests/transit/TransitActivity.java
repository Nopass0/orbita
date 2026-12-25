package dev.orbita.transit;

import android.app.ListActivity;
import android.content.SharedPreferences;
import android.os.Bundle;
import android.view.View;
import android.widget.ArrayAdapter;
import android.widget.ListView;
import android.widget.TextView;

/** A fictional route. Selecting a stop updates the fixed destination. */
public final class TransitActivity extends ListActivity {
    private static final String[] STOPS = {
        "Marina", "South Pier", "Observatory", "Planetarium", "University",
        "West Lane", "New Town", "Lime Avenue", "Nightingale Park", "Academy",
        "Civic Hall", "Old Bridge", "Theatre", "Market", "Cathedral Square",
        "Clock Tower", "Station", "Aquarium", "West Farm", "Fraser Street",
        "North Park", "Gallery", "Museum", "North Pier", "Lake Garden",
        "Birch Grove", "Blue Hills", "Brook", "Spring Bank", "Lighthouse"
    };

    private TextView destination;
    private SharedPreferences choices;

    protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        setContentView(R.layout.main);
        destination = (TextView) findViewById(R.id.destination);
        choices = getSharedPreferences("journey", MODE_PRIVATE);
        if (choices.getBoolean("chosen", false)) {
            int position = choices.getInt("position", -1);
            String stop = choices.getString("name", "");
            if (position >= 0 && position < 30 && STOPS[position].equals(stop)) {
                destination.setText(getString(R.string.stop, position + 1, stop));
            }
        }
        setListAdapter(new ArrayAdapter<String>(this, android.R.layout.simple_list_item_1, STOPS));
    }

    protected void onListItemClick(ListView parent, View view, int position, long id) {
        choices.edit()
                .putInt("position", position)
                .putString("name", STOPS[position])
                .putBoolean("chosen", true)
                .apply();
        destination.setText(getString(R.string.stop, position + 1, STOPS[position]));
    }
}
