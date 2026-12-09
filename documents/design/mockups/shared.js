// Builds the stand-in browser and shop page of the extension frames. `overlays` is the
// direction's own markup for pins and notes, placed inside the page; `side` is the side
// panel, `popup` the toolbar panel.
const ICON = `<svg viewBox="0 0 128 128"><rect x="8" y="8" width="112" height="112" rx="26" fill="#4750d4"/>
<rect x="26" y="30" width="76" height="18" rx="9" fill="#fff"/><rect x="26" y="56" width="76" height="18" rx="9" fill="#fff" fill-opacity=".82"/>
<rect x="26" y="82" width="54" height="18" rx="9" fill="#fff" fill-opacity=".58"/></svg>`;

function browser(el, { badge, badgeColor, save = "", totals = "", popup = "", side = "" }) {
  el.innerHTML = `
  <div class="bar"><div class="dots"><i></i><i></i><i></i></div>
    <div class="url">localhost:5173/cart</div>
    <div class="ext">${ICON}${badge ? `<b style="background:${badgeColor}">${badge}</b>` : ""}</div></div>
  <div class="view"><div class="page"><div class="shop">
    <header><strong>Shop</strong><span>Products</span><span>Orders</span><span>Cart (3)</span></header>
    <main><h3>Your cart</h3>
      <table><tr><th>Item</th><th>Qty</th><th>Price</th></tr>
        <tr><td>Enamel mug, green</td><td>2</td><td>18.00</td></tr>
        <tr><td>Linen tea towel</td><td>1</td><td>12.50</td></tr>
        <tr><td>Oak serving board</td><td>1</td><td>41.00</td></tr></table>
      <div class="totals"><div><span>Subtotal</span><span>71.50</span></div>
        <div><span>Shipping</span><span>4.90</span></div>
        <div class="sum"><span>Total</span><span>76.40</span></div>${totals}</div>
      <div class="actions"><span class="cancel">Cancel</span><span class="save">Save...${save}</span></div>
    </main></div>${popup}</div>${side}</div>`;
}
