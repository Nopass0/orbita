package dev.orbita.sensors;

import android.app.Activity;
import android.hardware.Sensor;
import android.hardware.SensorEvent;
import android.hardware.SensorEventListener;
import android.hardware.SensorManager;
import android.os.Bundle;
import android.view.Gravity;
import android.view.View;
import android.widget.Button;
import android.widget.LinearLayout;
import android.widget.TextView;

/** A foreground listener. Uses only the public Android sensor API. */
public final class SensorsActivity extends Activity
        implements View.OnClickListener, SensorEventListener {
    private SensorManager manager;
    private Sensor selected;
    private TextView status;
    private Button light, motion;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        manager = (SensorManager) getSystemService(SENSOR_SERVICE);
        LinearLayout column = new LinearLayout(this);
        column.setOrientation(LinearLayout.VERTICAL);
        status = new TextView(this);
        status.setGravity(Gravity.CENTER);
        status.setTextSize(21);
        status.setText("Choose a sensor");
        column.addView(status);

        light = new Button(this);
        light.setText("Light");
        light.setOnClickListener(this);
        column.addView(light);
        motion = new Button(this);
        motion.setText("Motion");
        motion.setOnClickListener(this);
        column.addView(motion);
        Button stop = new Button(this);
        stop.setText("Stop");
        stop.setOnClickListener(this);
        column.addView(stop);
        setContentView(column);
    }

    @Override public void onClick(View button) {
        if (button != motion && button != light) {
            getSystemService(SensorManager.class).unregisterListener(this);
            selected = null;
            status.setText("Stopped");
            return;
        }
        if (selected != null) manager.unregisterListener(this, selected);
        int type = button == light ? Sensor.TYPE_LIGHT : Sensor.TYPE_ACCELEROMETER;
        selected = manager.getDefaultSensor(type);
        if (selected == null) {
            status.setText("No sensor");
        } else if (manager.registerListener(this, selected, SensorManager.SENSOR_DELAY_NORMAL)) {
            status.setText("Listening");
        } else {
            status.setText("Unavailable");
        }
    }

    @Override public void onSensorChanged(SensorEvent event) {
        if (event.sensor != selected) return;
        if (event.sensor.getType() == Sensor.TYPE_LIGHT && event.values.length == 1) {
            status.setText("Light " + Math.round(event.values[0]) + " lx");
        } else if (event.sensor.getType() == Sensor.TYPE_ACCELEROMETER && event.values.length == 3) {
            status.setText("Y " + Math.round(event.values[1]) + " m/s²");
        }
    }

    @Override public void onAccuracyChanged(Sensor sensor, int accuracy) { }
}
