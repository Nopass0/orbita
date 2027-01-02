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
    private static final double[] ATMOSPHERE = {1013.25, 8434.5};
    private TextView summary;
    private TextView detail;
    private TextView average;
    private float lowest = Float.MAX_VALUE;
    private double total;
    private long samples;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        LinearLayout panel = new LinearLayout(this);
        panel.setOrientation(LinearLayout.VERTICAL);
        summary = new TextView(this);
        detail = new TextView(this);
        average = new TextView(this);
        panel.addView(summary);
        panel.addView(detail);
        panel.addView(average);
        setContentView(panel);
        SensorManager manager = getSystemService(SensorManager.class);
        Sensor sensor = manager.getDefaultSensor(Sensor.TYPE_PRESSURE);
        if (sensor != null && manager.registerListener(this, sensor, SensorManager.SENSOR_DELAY_NORMAL)) {
            summary.setText("Sampling pressure");
        } else {
            summary.setText("No barometer");
        }
    }

    private static double elevation(float pressure) {
        double ratio = ATMOSPHERE[0] / Math.max(1.0f, pressure);
        return Math.min(50000.0, Math.log(ratio) * ATMOSPHERE[1]);
    }

    private double mean(double pressure) {
        total += pressure;
        samples++;
        return total / samples;
    }

    @Override public void onSensorChanged(SensorEvent event) {
        float pressure = event.values[0];
        lowest = Math.min(lowest, pressure);
        int rounded = (int) Math.round(elevation(pressure));
        summary.setText(String.format(Locale.US, "%,d m at %.1f hPa", rounded, pressure));
        double difference = 100.0 * (pressure - lowest) / lowest;
        detail.setText(String.format(Locale.US, "Low %.2f hPa, +%.2f%%", lowest, difference));
        average.setText(String.format("Mean %.2f hPa · %s", mean(pressure), event.sensor.getName()));
    }

    @Override public void onAccuracyChanged(Sensor sensor, int accuracy) {}
}
