package dev.orbita.fares;

import android.app.Activity;
import android.content.Intent;
import android.os.Bundle;
import android.view.View;
import android.widget.TextView;

/** A local ticket cost estimate. No purchases, services or network. */
public final class FaresActivity extends Activity {
    private int passengers = 1;
    private TextView count;

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        setContentView(R.layout.main);
        count = (TextView) findViewById(R.id.count);
        update();
    }

    public void more(View view) {
        if (passengers < 12) passengers++;
        update();
    }

    public void less(View view) {
        if (passengers > 1) passengers--;
        update();
    }

    private void update() {
        count.setText(Integer.toString(passengers));
    }

    public void show(View view) {
        Intent details = new Intent(this, CostActivity.class);
        details.putExtra("group", passengers);
        startActivity(details);
    }
}
