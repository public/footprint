const { check } = require("../lib/rules");
describe("rules", () => {
  it("checks", () => check({ type: "x" }));
});
