package dev.moddedmc.companion;

import static org.junit.jupiter.api.Assertions.assertEquals;

import org.junit.jupiter.api.Test;

class CatalogueSearchTest {
    @Test
    void physicalWidthUsesReleasedCubicBounds() {
        int width = 162;
        assertEquals(10, CatalogueSearch.PhysicalGeometry.widthAt(width, true, 0));
        assertEquals(19, CatalogueSearch.PhysicalGeometry.widthAt(width, true, 50));
        assertEquals(86, CatalogueSearch.PhysicalGeometry.widthAt(width, true, 100));
        assertEquals(152, CatalogueSearch.PhysicalGeometry.widthAt(width, true, 150));
        assertEquals(162, CatalogueSearch.PhysicalGeometry.widthAt(width, true, 200));
        assertEquals(162, CatalogueSearch.PhysicalGeometry.widthAt(width, false, 0));
        assertEquals(152, CatalogueSearch.PhysicalGeometry.widthAt(width, false, 50));
        assertEquals(86, CatalogueSearch.PhysicalGeometry.widthAt(width, false, 100));
        assertEquals(19, CatalogueSearch.PhysicalGeometry.widthAt(width, false, 150));
        assertEquals(10, CatalogueSearch.PhysicalGeometry.widthAt(width, false, 200));
        assertEquals(10, CatalogueSearch.PhysicalGeometry.widthAt(width, false, 300));
    }
}
