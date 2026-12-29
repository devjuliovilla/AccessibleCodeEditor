<template> <!-- Contrae aquí: 4 líneas -->
  <button @click="sumar">
    {{ total }}
  </button>
</template>

<script>
export default {
  methods: { // Contrae aquí: 4 líneas
    sumar() {
      this.total += 1;
    },
  },
};
</script>
