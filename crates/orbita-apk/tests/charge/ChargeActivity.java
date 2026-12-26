package dev.orbita.charge;

import android.app.Activity;
import android.content.Intent;
import android.content.IntentFilter;
import android.os.BatteryManager;
import android.os.Bundle;
import android.widget.Button;
import android.widget.LinearLayout;
import android.widget.TextView;

/** The sticky Intent is a snapshot. No receiver is registered. */
public final class ChargeActivity extends Activity {
    @Override protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        LinearLayout column = new LinearLayout(this);
        column.setOrientation(LinearLayout.VERTICAL);
        TextView output = new TextView(this);
        Button refresh = new Button(this);
        refresh.setText("Refresh");
        refresh.setOnClickListener(v -> output.setText(readStatus()));
        column.addView(output);
        column.addView(refresh);
        setContentView(column);
        output.setText(readStatus());
    }

    private String readStatus() {
        Intent state = registerReceiver(null, new IntentFilter(Intent.ACTION_BATTERY_CHANGED));
        BatteryManager service = (BatteryManager) getSystemService(BATTERY_SERVICE);
        BatteryManager typed = getSystemService(BatteryManager.class);
        int percent = service.getIntProperty(BatteryManager.BATTERY_PROPERTY_CAPACITY);
        if (!state.getBooleanExtra(BatteryManager.EXTRA_PRESENT, false)) {
            return percent == Integer.MIN_VALUE ? "No battery" : "Unexpected reading";
        }
        int level = state.getIntExtra(BatteryManager.EXTRA_LEVEL, -1);
        int scale = state.getIntExtra(BatteryManager.EXTRA_SCALE, -1);
        int status = state.getIntExtra(BatteryManager.EXTRA_STATUS, -1);
        if (scale != 100 || percent != level) return "Inconsistent readings";
        String label = typed.isCharging() ? "Charging"
                : status == BatteryManager.BATTERY_STATUS_DISCHARGING ? "Discharging"
                : status == BatteryManager.BATTERY_STATUS_NOT_CHARGING ? "Idle" : "Unknown";
        return "Battery " + percent + "%\n" + label;
    }
}
