package dev.orbita.compass;

import android.app.Activity;
import android.hardware.Sensor;
import android.hardware.SensorEvent;
import android.hardware.SensorEventListener;
import android.hardware.SensorManager;
import android.os.Bundle;
import android.view.View;
import android.widget.Button;
import android.widget.LinearLayout;
import android.widget.TextView;
import java.util.Locale;

/** Magnetic heading relative to the top of the handset, not true north. */
public final class CompassActivity extends Activity
        implements SensorEventListener, View.OnClickListener {
    private SensorManager manager;
    private float[] gravity;
    private float[] magnetic;
    private final float[] rotation = new float[9];
    private final float[] inclination = new float[9];
    private final float[] angles = new float[3];
    private TextView heading;
    private TextView detail;

    @Override protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        heading = new TextView(this);
        detail = new TextView(this);
        root.addView(heading);
        root.addView(detail);
        Button stop = new Button(this);
        stop.setText("Stop");
        stop.setOnClickListener(this);
        root.addView(stop);
        setContentView(root);
        manager = getSystemService(SensorManager.class);
        Sensor a = manager.getDefaultSensor(Sensor.TYPE_ACCELEROMETER);
        Sensor m = manager.getDefaultSensor(Sensor.TYPE_MAGNETIC_FIELD);
        if (a == null || m == null
                || !manager.registerListener(this, a, SensorManager.SENSOR_DELAY_NORMAL)
                || !manager.registerListener(this, m, SensorManager.SENSOR_DELAY_NORMAL)) {
            manager.unregisterListener(this);
            heading.setText("No compass");
            return;
        }
        heading.setText("Waiting for both sensors");
    }

    @Override public void onSensorChanged(SensorEvent event) {
        if (event.sensor.getType() == Sensor.TYPE_ACCELEROMETER) {
            gravity = event.values.clone();
        } else {
            if (magnetic == null) magnetic = new float[3];
            System.arraycopy(event.values, 0, magnetic, 0, 3);
        }
        if (gravity == null || magnetic == null) return;
        if (!SensorManager.getRotationMatrix(rotation, inclination, gravity, magnetic)) {
            heading.setText("Unstable field");
            detail.setText("");
            return;
        }
        float[] a = SensorManager.getOrientation(rotation, angles);
        int azimuth = (int) Math.round(Math.toDegrees(a[0]));
        if (azimuth < 0) azimuth += 360;
        heading.setText(String.format(Locale.US, "Magnetic heading %d°", azimuth));
        int dip = (int) Math.round(Math.toDegrees(SensorManager.getInclination(inclination)));
        detail.setText(String.format(Locale.US, "Inclination %d°", dip));
    }

    @Override public void onClick(View view) {
        manager.unregisterListener(this);
        heading.setText("Stopped");
        detail.setText("");
    }

    @Override public void onAccuracyChanged(Sensor sensor, int accuracy) {}
}
