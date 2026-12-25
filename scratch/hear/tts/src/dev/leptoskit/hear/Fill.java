package dev.leptoskit.hear;

import android.app.assist.AssistStructure;
import android.os.CancellationSignal;
import android.service.autofill.AutofillService;
import android.service.autofill.Dataset;
import android.service.autofill.FillCallback;
import android.service.autofill.FillRequest;
import android.service.autofill.FillResponse;
import android.service.autofill.SaveCallback;
import android.service.autofill.SaveRequest;
import android.util.Log;
import android.view.autofill.AutofillId;
import android.view.autofill.AutofillValue;
import android.widget.RemoteViews;

/** Offers one saved address for whatever field has focus, as a password manager does. */
public final class Fill extends AutofillService {
    @Override
    public void onFillRequest(FillRequest request, CancellationSignal signal, FillCallback callback) {
        AssistStructure structure = request.getFillContexts().get(request.getFillContexts().size() - 1).getStructure();
        AutofillId field = null;
        for (int i = 0; i < structure.getWindowNodeCount() && field == null; i++) {
            field = focused(structure.getWindowNodeAt(i).getRootViewNode());
        }
        Log.i("HEARFILL", "asked for " + field);
        if (field == null) {
            callback.onSuccess(null);
            return;
        }
        RemoteViews row = new RemoteViews(getPackageName(), android.R.layout.simple_list_item_1);
        row.setTextViewText(android.R.id.text1, "Saved address");
        Dataset saved = new Dataset.Builder(row).setValue(field, AutofillValue.forText("ada@example.com")).build();
        callback.onSuccess(new FillResponse.Builder().addDataset(saved).build());
    }

    @Override
    public void onSaveRequest(SaveRequest request, SaveCallback callback) {
        callback.onSuccess();
    }

    private static AutofillId focused(AssistStructure.ViewNode node) {
        if (node.isFocused() && node.getAutofillType() == android.view.View.AUTOFILL_TYPE_TEXT) return node.getAutofillId();
        for (int i = 0; i < node.getChildCount(); i++) {
            AutofillId found = focused(node.getChildAt(i));
            if (found != null) return found;
        }
        return null;
    }
}
