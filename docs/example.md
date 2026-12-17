# Why did the API send the same order twice?

Your server saved the order. Then the connection dropped before the
client received a response. The client tried again.

**A timeout tells you the reply never arrived.** It tells you nothing
about whether the server finished the work.

## Give each order an identity

Generate a key once, when the customer clicks Buy. Reuse that key
on every retry of the same checkout.

```js
const key = crypto.randomUUID()

await retry(() => fetch("/orders", {
  method: "POST",
  headers: { "Idempotency-Key": key },
  body: JSON.stringify(order)
}))
```

On the server, store the key and the order together in one transaction.
Enforce uniqueness on the customer and key. If the same request arrives
again, return the saved result.

## Try it yourself

Move the call to `randomUUID()` inside the retry function. What changes
when the network drops?

Every retry now gets a new identity. The server sees two different
orders even though the customer clicked Buy only once.
