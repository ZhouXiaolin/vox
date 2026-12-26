// A Rex-style config for tests/plugins.test.tsx.
rex.action({
  name: "hello",
  title: "Hello: Pick a Fruit",
  run() {
    const choice = rex.ui.pick({
      title: "Pick a fruit",
      items: [{ id: "apple", title: "Apple" }, { id: "pear", title: "Pear" }],
    });
    throw new Error("picked " + (choice === undefined ? "cancelled" : choice));
  },
});
