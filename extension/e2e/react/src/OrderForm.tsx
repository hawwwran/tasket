import { Fragment } from "react";
import { Badge } from "./Badge";
import { SaveButton } from "./SaveButton";

// The page the user looks at: it uses SaveButton, which renders the <button>.
export function OrderForm({ order }: { order: number }) {
  return (
    <form onSubmit={(event) => event.preventDefault()}>
      <Fragment>
        <h1>Order {order}</h1>
        <Badge>New</Badge>
      </Fragment>
      <>
        <SaveButton onClick={() => console.log("saved")}>Save...</SaveButton>
      </>
    </form>
  );
}
