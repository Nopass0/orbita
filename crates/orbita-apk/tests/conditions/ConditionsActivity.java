package dev.orbita.conditions;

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

/** A tiny field monitor. All conversions are performed by the Android sensor service. */
public final class ConditionsActivity extends Activity
        implements View.OnClickListener, SensorEventListener {
    private SensorManager manager;
    private Sensor sensor;
    private TextView status;
    private Button next;
    private int type;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        manager = getSystemService(SensorManager.class);
        LinearLayout panel = new LinearLayout(this);
        panel.setOrientation(LinearLayout.VERTICAL);
        status = new TextView(this);
        status.setGravity(Gravity.CENTER);
        status.setTextSize(21);
        status.setText("Choose Next");
        panel.addView(status);
        next = new Button(this);
        next.setText("Next sensor");
        next.setOnClickListener(this);
        panel.addView(next);
        Button stop = new Button(this);
        stop.setText("Stop");
        stop.setOnClickListener(this);
        panel.addView(stop);
        setContentView(panel);
    }

    @Override public void onClick(View v) {
        manager.unregisterListener(this);
        sensor = null;
        if (v != next) {
            type = 0;
            status.setText("Stopped");
            return;
        }
        if (type == Sensor.TYPE_GYROSCOPE) type = Sensor.TYPE_MAGNETIC_FIELD;
        else if (type == Sensor.TYPE_MAGNETIC_FIELD) type = Sensor.TYPE_PROXIMITY;
        else if (type == Sensor.TYPE_PROXIMITY) type = Sensor.TYPE_PRESSURE;
        else if (type == Sensor.TYPE_PRESSURE) type = Sensor.TYPE_RELATIVE_HUMIDITY;
        else if (type == Sensor.TYPE_RELATIVE_HUMIDITY) type = Sensor.TYPE_AMBIENT_TEMPERATURE;
        else type = Sensor.TYPE_GYROSCOPE;

        sensor = manager.getDefaultSensor(type);
        if (sensor == null) {
            status.setText("No sensor");
        } else if (manager.registerListener(this, sensor, SensorManager.SENSOR_DELAY_NORMAL)) {
            status.setText(sensor.getStringType());
        } else {
            status.setText("Unavailable");
        }
    }

    @Override public void onSensorChanged(SensorEvent event) {
        if (event.sensor != sensor || event.sensor.getType() != type) return;
        int value = Math.round(event.values[0]);
        if (type == Sensor.TYPE_GYROSCOPE) status.setText("Gyro X " + value + " rad/s");
        else if (type == Sensor.TYPE_MAGNETIC_FIELD) status.setText("Field X " + value + " µT");
        else if (type == Sensor.TYPE_PROXIMITY) status.setText("Distance " + value + " cm");
        else if (type == Sensor.TYPE_PRESSURE) status.setText("Pressure " + value + " hPa");
        else if (type == Sensor.TYPE_RELATIVE_HUMIDITY) status.setText("Humidity " + value + "%");
        else if (type == Sensor.TYPE_AMBIENT_TEMPERATURE) status.setText("Air " + value + " °C");
    }

    @Override public void onAccuracyChanged(Sensor sensor, int accuracy) { }
}
