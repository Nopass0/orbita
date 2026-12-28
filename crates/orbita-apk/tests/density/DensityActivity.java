package dev.orbita.density;

import android.app.Activity;
import android.content.SharedPreferences;
import android.os.Bundle;
import android.view.View;
import android.widget.Button;

/** Compare the current display with Android's mdpi, hdpi and ldpi scales. */
public final class DensityActivity extends Activity implements View.OnClickListener {
    private Button card;
    private SharedPreferences readings;
    private int index;

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        readings = getSharedPreferences("readings", MODE_PRIVATE);
        card = new Button(this);
        card.setText(readings.getString("last", "Compare screen density"));
        card.setOnClickListener(this);
        setContentView(card);
    }

    @Override
    public void onClick(View view) {
        float density = getResources().getDisplayMetrics().density;
        float target = index == 0 ? 1.0f : index == 1 ? 1.5f : 0.75f;
        String relation;
        if (density < target) {
            relation = "Below ";
        } else if (density > target) {
            relation = "Above ";
        } else {
            relation = "Matches ";
        }
        String result = relation + Math.round(160 * target) + " dpi";
        card.setText(result);
        readings.edit().putString("last", result).apply();
        index = (index + 1) % 3;
    }
}
