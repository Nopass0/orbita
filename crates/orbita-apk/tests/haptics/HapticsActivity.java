package dev.orbita.haptics;

import android.app.Activity;
import android.os.Bundle;
import android.os.VibrationEffect;
import android.os.Vibrator;
import android.view.Gravity;
import android.view.View;
import android.widget.Button;
import android.widget.LinearLayout;
import android.widget.TextView;

/** Uses only public Android API. The driver decides whether a request takes effect. */
public final class HapticsActivity extends Activity implements View.OnClickListener {
    private TextView status;
    private Button pulse, cancel;

    @Override protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        LinearLayout column = new LinearLayout(this);
        column.setOrientation(LinearLayout.VERTICAL);

        status = new TextView(this);
        status.setTextSize(21);
        status.setGravity(Gravity.CENTER);
        column.addView(status);

        pulse = new Button(this);
        pulse.setText("Pulse");
        pulse.setOnClickListener(this);
        column.addView(pulse);

        cancel = new Button(this);
        cancel.setText("Cancel");
        cancel.setOnClickListener(this);
        column.addView(cancel);

        Button refresh = new Button(this);
        refresh.setText("Refresh");
        refresh.setOnClickListener(this);
        column.addView(refresh);

        setContentView(column);
        refreshStatus();
    }

    private void refreshStatus() {
        Vibrator motor = (Vibrator) getSystemService(VIBRATOR_SERVICE);
        status.setText(motor.hasVibrator() ? "Vibrator ready" : "No vibrator");
    }

    @Override public void onClick(View button) {
        Vibrator motor = getSystemService(Vibrator.class);
        if (button == pulse && motor.hasVibrator()) {
            if (motor.hasAmplitudeControl()) {
                motor.vibrate(VibrationEffect.createOneShot(80L, 150));
            } else {
                motor.vibrate(80L);
            }
            status.setText("Pulse requested");
        } else if (button == cancel) {
            motor.cancel();
            status.setText("Cancel requested");
        } else {
            refreshStatus();
        }
    }
}
