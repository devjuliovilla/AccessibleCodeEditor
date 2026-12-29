#include <string>

struct Saludo { // Contrae aquí: 5 líneas
    std::string texto() const { // Contrae aquí: 3 líneas
        char llave = '}';
        return std::string("Hola ") + llave;
    }
};
