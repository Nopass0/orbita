package dev.orbita.returning;

import android.app.Activity;
import android.content.Intent;
import android.net.Uri;
import android.os.Bundle;
import android.view.View;
import android.widget.Button;
import android.widget.LinearLayout;
import android.widget.TextView;

/** Local integration fixture only. No identity provider or user data.
 * The fixed test discriminator must never be used for sign-in. */
public final class ReturningActivity extends Activity implements View.OnClickListener {
    @Override protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        LinearLayout column = new LinearLayout(this);
        column.setOrientation(LinearLayout.VERTICAL);
        TextView title = new TextView(this);
        Button button = new Button(this);
        Uri reply = getIntent().getData();
        if (reply == null) {
            title.setText("Browser round trip");
            button.setText("Continue");
        } else {
            title.setText(reply.getQueryParameter("result"));
            button.setText("Back");
        }
        button.setOnClickListener(this);
        column.addView(title);
        column.addView(button);
        setContentView(column);
    }

    @Override public void onClick(View v) {
        if (getIntent().getData() != null) {
            finish();
            return;
        }
        startActivity(new Intent(Intent.ACTION_VIEW, Uri.parse(
            "https://10.0.2.101/complete?redirect_uri=dev.orbita.returning%3A%2F%2Fcallback%2Ffinish&state=DemoRequest123456")));
    }
}
