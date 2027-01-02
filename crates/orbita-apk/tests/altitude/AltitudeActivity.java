package dev.orbita.altitude;

import android.app.Activity;
import android.hardware.Sensor;
import android.hardware.SensorEvent;
import android.hardware.SensorEventListener;
import android.hardware.SensorManager;
import android.os.Bundle;
import android.widget.LinearLayout;
import android.widget.TextView;
import java.util.Locale;

/** Estimate height in an isothermal atmosphere with reference pressure 1013.25 hPa. */
public final class AltitudeActivity extends Activity implements SensorEventListener {
    private TextView summary;
    private TextView detail;
    private float lowest = Float.MAX_VALUE;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        LinearLayout panel = new LinearLayout(this);
        panel.setOrientation(LinearLayout.VERTICAL);
        summary = new TextView(this);
        detail = new TextView(this);
        panel.addView(summary);
        panel.addView(detail);
        setContentView(panel);
        SensorManager manager = getSystemService(SensorManager.class);
        Sensor sensor = manager.getDefaultSensor(Sensor.TYPE_PRESSURE);
        if (sensor != null && manager.registerListener(this, sensor, SensorManager.SENSOR_DELAY_NORMAL)) {
            summary.setText("Sampling pressure");
        } else {
            summary.setText("No barometer");
        }
    }

    private static String elevation(float pressure) {
        double ratio = 1013.25 / Math.max(1.0f, pressure);
        double height = Math.min(50000.0, Math.log(ratio) * 8434.5);
        int rounded = (int) Math.round(height);
        return String.format(Locale.US, "%,d m", rounded);
    }

    @Override public void onSensorChanged(SensorEvent event) {
        float pressure = event.values[0];
        lowest = Math.min(lowest, pressure);
        summary.setText(String.format(Locale.US, "%s at %.1f hPa", elevation(pressure), pressure));
        double difference = 100.0 * (pressure - lowest) / lowest;
        detail.setText(String.format(Locale.US, "Low %.2f hPa, +%.2f%%", lowest, difference));
    }

    @Override public void onAccuracyChanged(Sensor sensor, int accuracy) {}
}
