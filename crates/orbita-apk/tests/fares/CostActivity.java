package dev.orbita.fares;

import android.app.Activity;
import android.os.Bundle;
import android.view.View;
import android.widget.TextView;

public final class CostActivity extends Activity {
    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        setContentView(R.layout.detail);
        int group = getIntent().getIntExtra("group", 1);
        int fare = group >= 4 ? 180 : 200;
        TextView amount = (TextView) findViewById(R.id.amount);
        amount.setText(Integer.toString(group * fare));
    }

    // The launcher class also declares show(View). XML is scoped to
    // the Activity owning the view, including when the names are equal.
    public void show(View view) {
        finish();
    }
}
