package dev.orbita.choices;

import android.app.Activity;
import android.os.Bundle;
import android.view.View;
import android.widget.Button;

/** Tap to cycle through a set of HTTP status cards, including an unknown code. */
public final class ChoiceActivity extends Activity implements View.OnClickListener {
    private Button card;
    private int index;

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        card = new Button(this);
        card.setOnClickListener(this);
        setContentView(card);
        refresh();
    }

    @Override
    public void onClick(View view) {
        index = (index + 1) % 5;
        refresh();
    }

    private void refresh() {
        int status;
        switch (index) {
            case 0: status = 200; break;
            case 1: status = 301; break;
            case 2: status = 404; break;
            case 3: status = 503; break;
            default: status = -1;
        }
        String text;
        switch (status) {
            case 200: text = "200 OK"; break;
            case 301: text = "301 Moved Permanently"; break;
            case 404: text = "404 Not Found"; break;
            case 503: text = "503 Service Unavailable"; break;
            default: text = "Unknown status";
        }
        card.setText(text);
    }
}
