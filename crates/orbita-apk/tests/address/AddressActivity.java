package dev.orbita.address;

import android.app.Activity;
import android.os.Bundle;
import android.view.View;
import android.widget.Button;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.TextView;
import java.net.URI;
import java.net.URISyntaxException;

/** Inspect pasted URI components offline, without sending a request. */
public final class AddressActivity extends Activity implements View.OnClickListener {
    private TextView result;
    private EditText source;

    @Override protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        LinearLayout column = new LinearLayout(this);
        column.setOrientation(LinearLayout.VERTICAL);
        result = new TextView(this);
        result.setText("URI parts");
        source = new EditText(this);
        source.setText("https://docs.example/a%2Fb?q=%23");
        Button button = new Button(this);
        button.setText("Inspect");
        button.setOnClickListener(this);
        column.addView(result);
        column.addView(source);
        column.addView(button);
        setContentView(column);
    }

    private static URI parse(String text) {
        try {
            return new URI(text);
        } catch (URISyntaxException ignored) {
            return null;
        }
    }

    @Override public void onClick(View view) {
        URI uri = parse(source.getText().toString());
        if (uri == null) {
            result.setText("Invalid URI");
        } else if (uri.getHost() == null) {
            result.setText("No server host");
        } else {
            StringBuilder out = new StringBuilder();
            if (uri.getScheme() != null) {
                out.append(uri.getScheme()).append(" ");
            }
            out.append(uri.getHost()).append(" ").append(uri.getRawPath());
            if (uri.getRawQuery() != null) {
                out.append(" ").append(uri.getRawQuery());
            }
            result.setText(out.toString());
        }
    }
}
