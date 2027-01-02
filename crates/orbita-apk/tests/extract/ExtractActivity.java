package dev.orbita.extract;

import android.app.Activity;
import android.os.Bundle;
import android.view.View;
import android.widget.Button;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.TextView;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

/** Find a ticket in pasted text, without opening a URL. */
public final class ExtractActivity extends Activity implements View.OnClickListener {
    private EditText source;
    private TextView ticket;

    @Override protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        LinearLayout column = new LinearLayout(this);
        column.setOrientation(LinearLayout.VERTICAL);
        ticket = new TextView(this);
        ticket.setText("Ticket number");
        source = new EditText(this);
        source.setText("Open https://docs.example/ORD-204");
        Button button = new Button(this);
        button.setText("Find ticket");
        button.setOnClickListener(this);
        column.addView(ticket);
        column.addView(source);
        column.addView(button);
        setContentView(column);
    }

    @Override public void onClick(View view) {
        Pattern url = Pattern.compile("(?i)(?<![\\w.@-])(?:https?://)?docs\\.example/[^\\s]+");
        Pattern id = Pattern.compile("[A-Z]{2,5}-[0-9]{1,6}");
        Matcher match = url.matcher(source.getText().toString());
        while (match.find()) {
            String[] parts = match.group().split("/");
            String candidate = parts[parts.length - 1];
            if (id.matcher(candidate).matches()) {
                ticket.setText(candidate);
                return;
            }
        }
        ticket.setText("No ticket");
    }
}
