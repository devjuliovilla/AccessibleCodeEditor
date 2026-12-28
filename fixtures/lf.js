const items = [1, 2, 3];

function total(list) {
  // suma simple
  return list.reduce((a, b) => a + b, 0);
}

console.log(`Total: ${total(items)}`);
