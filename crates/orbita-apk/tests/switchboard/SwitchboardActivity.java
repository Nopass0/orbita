package dev.orbita.switchboard;

import android.app.Activity;
import android.os.Bundle;
import android.view.View;
import android.widget.AdapterView;
import android.widget.ArrayAdapter;
import android.widget.Spinner;
import android.widget.TextView;

/** Two independent adapters with different inherited callbacks. */
public final class SwitchboardActivity extends Activity {
    private static abstract class Pick implements AdapterView.OnItemSelectedListener {
        @Override public void onNothingSelected(AdapterView<?> parent) {}
    }

    private static final String[] PLACES = { "Seoul", "Prague", "Lima" };
    private static final String[] SHIFTS = { "Dawn", "Noon", "Dusk" };
    TextView place;
    TextView shift;

    @Override protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        setContentView(R.layout.main);
        place = (TextView) findViewById(R.id.place);
        shift = (TextView) findViewById(R.id.shift);

        Spinner locations = (Spinner) findViewById(R.id.locations);
        ArrayAdapter<String> cities = new ArrayAdapter<String>(
            this, android.R.layout.simple_spinner_item, PLACES);
        cities.setDropDownViewResource(android.R.layout.simple_spinner_dropdown_item);
        locations.setAdapter(cities);
        locations.setSelection(1);
        locations.setOnItemSelectedListener(new Pick() {
            @Override public void onItemSelected(AdapterView<?> parent, View row, int i, long id) {
                place.setText(((TextView) row).getText());
            }
        });

        Spinner times = (Spinner) findViewById(R.id.times);
        ArrayAdapter<String> schedule = new ArrayAdapter<String>(
            this, android.R.layout.simple_spinner_item, SHIFTS);
        schedule.setDropDownViewResource(android.R.layout.simple_spinner_dropdown_item);
        times.setAdapter(schedule);
        times.setSelection(2);
        times.setOnItemSelectedListener(new Pick() {
            @Override public void onItemSelected(AdapterView<?> parent, View row, int i, long id) {
                shift.setText(((TextView) row).getText());
            }
        });
    }
}
