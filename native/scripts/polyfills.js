// Loaded before the app on sets from 2020, whose Chromium 68 lacks these.
(function () {
  function add(to, name, value) {
    if (!to[name]) Object.defineProperty(to, name, { configurable: true, writable: true, value: value });
  }
  if (typeof globalThis === 'undefined') window.globalThis = window;
  add(window, 'queueMicrotask', function (run) {
    Promise.resolve().then(run).catch(function (error) {
      setTimeout(function () {
        throw error;
      });
    });
  });
  function flatten(list, depth, into) {
    for (var i = 0; i < list.length; i++) {
      if (depth > 0 && Array.isArray(list[i])) flatten(list[i], depth - 1, into);
      else if (i in list) into.push(list[i]);
    }
    return into;
  }
  add(Array.prototype, 'flat', function (depth) {
    return flatten(this, depth === undefined ? 1 : depth, []);
  });
  add(Array.prototype, 'flatMap', function (run, self) {
    return flatten(this.map(run, self), 1, []);
  });
  function at(index) {
    var n = Math.trunc(index) || 0;
    return this[n < 0 ? n + this.length : n];
  }
  add(Array.prototype, 'at', at);
  add(String.prototype, 'at', at);
  add(Array.prototype, 'findLastIndex', function (test, self) {
    for (var i = this.length - 1; i >= 0; i--) if (test.call(self, this[i], i, this)) return i;
    return -1;
  });
  add(Array.prototype, 'findLast', function (test, self) {
    var i = this.findLastIndex(test, self);
    return i < 0 ? undefined : this[i];
  });
  add(Object, 'fromEntries', function (entries) {
    var made = {};
    Array.from(entries).forEach(function (entry) {
      made[entry[0]] = entry[1];
    });
    return made;
  });
  add(Object, 'hasOwn', function (object, key) {
    return Object.prototype.hasOwnProperty.call(object, key);
  });
  add(Promise, 'allSettled', function (all) {
    return Promise.all(
      Array.from(all, function (one) {
        return Promise.resolve(one).then(
          function (value) {
            return { status: 'fulfilled', value: value };
          },
          function (reason) {
            return { status: 'rejected', reason: reason };
          },
        );
      }),
    );
  });
  add(String.prototype, 'replaceAll', function (find, put) {
    if (find instanceof RegExp) return this.replace(find, put);
    var safe = String(find).replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
    return this.replace(new RegExp(safe, 'g'), put);
  });
})();
