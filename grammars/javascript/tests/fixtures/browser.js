/* A script in the older style: IIFE, var, prototypes. */
(function (window, $) {
  var defaults = {
    speed: 300,
    'z-index': 10,
    onOpen: function () {},
    easing: "swing",
  };

  function Dialog(element, options) {
    this.$el = $(element);
    this.options = $.extend({}, defaults, options || {});
    this.isOpen = false;
    this.init();
  }

  Dialog.prototype.init = function () {
    var self = this;
    this.$el.on('click', '.close', function (event) {
      event.preventDefault();
      self.close();
    }.bind(this));
    document.addEventListener("keydown", function (e) {
      if (e.keyCode === 27 && self.isOpen) self.close();
    }, false);
  };

  Dialog.prototype.open = function () {
    if (this.isOpen) return;
    this.isOpen = !this.isOpen;
    this.$el.css({ top: window.scrollY + 40 + 'px', opacity: 0 })
      .animate({ opacity: 1 }, this.options.speed);
  };

  for (var key in defaults) {
    if (!defaults.hasOwnProperty(key)) continue;
    Dialog.defaults[key] = defaults[key];
  }

  var i = 0, total = 0, list = [1, 2, 3];
  for (i = 0; i < list.length; i++) {
    total = total + list[i] * 2 - 1;
  }
  while (i-- > 0) {
    if (i % 2 === 0) { continue; }
    total <<= 1;
  }
  do {
    i += 1;
  } while (i < 10);

  outer: for (var a = 0; ; a++) {
    switch (a) {
      case 0:
      case 1:
        break;
      case 2: {
        break outer;
      }
      default:
        total = a ? a : -a;
    }
  }

  window.Dialog = Dialog;
  delete window.oldDialog;
  typeof module !== 'undefined' && (module.exports = Dialog);
})(window, jQuery);
