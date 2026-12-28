package dev.orbita.beacon;

import android.app.Activity;
import android.content.SharedPreferences;
import android.os.Bundle;
import android.view.View;
import android.widget.TextView;

/** Decode a simulated weather beacon's readings and remember the last one shown. */
public final class BeaconActivity extends Activity {
    private SharedPreferences readings;
    private TextView output;

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        setContentView(R.layout.main);
        readings = getSharedPreferences("readings", MODE_PRIVATE);
        output = (TextView) findViewById(R.id.reading);
        output.setText(readings.getString("last", "Choose a reading"));
    }

    public void battery(View view) {
        // The battery gauge transmits its percentage with all bits inverted.
        int percent = ~readings.getInt("battery", 0xffffffa8);
        show("Battery " + percent + "%");
    }

    public void temperature(View view) {
        float belowZero = readings.getInt("frost", 25) * 0.5f;
        show("Air " + Math.round(-belowZero) + " °C");
    }

    // Both tagged words carry a 16-bit payload. Only altitude is signed.
    public void station(View view) {
        int code = (char) readings.getInt("station", 0x1234ffe7);
        show("Station " + code);
    }

    public void altitude(View view) {
        int metres = (short) readings.getInt("altitude", 0x5678ffe7);
        show("Altitude " + metres + " m");
    }

    private void show(String text) {
        output.setText(text);
        readings.edit().putString("last", text).apply();
    }
}
