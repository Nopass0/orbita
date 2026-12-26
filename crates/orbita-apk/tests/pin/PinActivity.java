package dev.orbita.pin;

import android.app.Activity;
import android.content.Intent;
import android.os.Bundle;
import android.view.View;
import android.widget.EditText;
import android.widget.TextView;

/** Save one immutable string in a listener, without storage or a service. */
public final class PinActivity extends Activity {
    private TextView message;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        setContentView(R.layout.main);
        message = (TextView) findViewById(R.id.message);
        final EditText entry = (EditText) findViewById(R.id.entry);
        final View show = findViewById(R.id.show);
        findViewById(R.id.pin).setOnClickListener(new View.OnClickListener() {
            @Override public void onClick(View v) {
                bind(show, entry.getText().toString());
            }
        });
        findViewById(R.id.clear).setOnClickListener(v -> {
            show.setOnClickListener(null);
            message.setText(R.string.name);
        });
        findViewById(R.id.detail).setOnClickListener(v ->
            startActivity(new Intent(this, DetailActivity.class)));
    }

    private void bind(View button, String text) {
        message.setText(R.string.pin);
        button.setOnClickListener(v -> message.setText(text));
    }
}
