package dev.orbita.application;

import android.app.Activity;
import android.content.SharedPreferences;
import android.content.Intent;
import android.os.Bundle;
import android.view.View;
import android.widget.Button;
import android.widget.LinearLayout;
import android.widget.TextView;

public final class StartActivity extends Activity implements View.OnClickListener {
    @Override protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        SharedPreferences journal = getSharedPreferences("journal", MODE_PRIVATE);
        LinearLayout column = new LinearLayout(this);
        column.setOrientation(LinearLayout.VERTICAL);
        TextView title = new TextView(this);
        title.setText("Application launches");
        TextView owner = new TextView(this);
        owner.setText(journal.getString("owner", "Unknown"));
        TextView count = new TextView(this);
        count.setText(Integer.toString(journal.getInt("launches", 0)));
        Button button = new Button(this);
        button.setText("Next screen");
        button.setOnClickListener(this);
        column.addView(title);
        column.addView(owner);
        column.addView(count);
        column.addView(button);
        setContentView(column);
    }

    @Override public void onClick(View view) {
        startActivity(new Intent(this, NextActivity.class));
    }
}
