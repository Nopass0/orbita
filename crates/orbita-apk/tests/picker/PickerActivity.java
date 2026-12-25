package dev.orbita.picker;

import android.app.Activity;
import android.os.Bundle;
import android.text.Editable;
import android.text.TextWatcher;
import android.view.View;
import android.widget.AdapterView;
import android.widget.ArrayAdapter;
import android.widget.AutoCompleteTextView;
import android.widget.GridView;
import android.widget.Spinner;
import android.widget.TextView;

/** Local place names. No permissions, data files or accounts. */
public final class PickerActivity extends Activity implements TextWatcher,
        AdapterView.OnItemSelectedListener, AdapterView.OnItemClickListener {
    private static final String[] PLACES = {
        "Sofia", "South Pier", "South Park", "North Gate", "Riverside",
        "Rose Hill", "Bridge", "Old Port", "Central", "Hillside"
    };
    private AutoCompleteTextView search;
    private TextView name;

    protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        setContentView(R.layout.main);
        name = (TextView) findViewById(R.id.name);
        search = (AutoCompleteTextView) findViewById(R.id.search);
        search.setAdapter(new ArrayAdapter<String>(this,
            android.R.layout.simple_dropdown_item_1line, PLACES));
        search.addTextChangedListener(this);

        Spinner spinner = (Spinner) findViewById(R.id.place);
        spinner.setOnItemSelectedListener(this);
        ArrayAdapter<String> choices = new ArrayAdapter<String>(this,
            android.R.layout.simple_spinner_item, PLACES);
        choices.setDropDownViewResource(android.R.layout.simple_spinner_dropdown_item);
        spinner.setAdapter(choices);

        GridView grid = (GridView) findViewById(R.id.grid);
        grid.setAdapter(new ArrayAdapter<String>(this, R.layout.tile, PLACES));
        grid.setOnItemClickListener(this);
    }

    public void onItemClick(AdapterView<?> parent, View item, int position, long id) {
        name.setText(PLACES[position]);
    }

    public void onItemSelected(AdapterView<?> parent, View item, int position, long id) {
        name.setText(PLACES[position]);
    }

    public void onNothingSelected(AdapterView<?> parent) {
        name.setText("");
    }

    public void beforeTextChanged(CharSequence original, int start, int removed, int inserted) {}
    public void onTextChanged(CharSequence value, int start, int removed, int inserted) {
        name.setText(search.getText());
    }
    public void afterTextChanged(Editable value) {}
}
